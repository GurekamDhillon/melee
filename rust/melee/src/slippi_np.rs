//! `melee slippi-netplay`: one peer of a Slippi-protocol direct 1v1 (ENet + Slippi's online messages,
//! `melee_net::slippi`) on the native engine, with Slippi online mode on (InitOnlinePlay's seed and SyncRNG, the online
//! desync checksum). The pads are the scenario script split by port (the decider plays port 1, the other port 2).
//! Every finalized checksum we send is compared with the one the peer sends for the same frame, as Slippi's ASM does.
//!
//! ```text
//! melee slippi-netplay --host --port 51600 --peer 127.0.0.1:51601 [--delay 2] [--lag-ms N] [--loss-pct P] [--frames N] [--out F.csv]
//! melee slippi-netplay --join --port 51601 --peer 127.0.0.1:51600 [...]
//! [--slp FILE.slp [--slp-ids "NAME|CODE,NAME|CODE"]] [--spectator-port N]   (the match's replay; its broadcast)
//! ```
//! Direct and local only: no matchmaking, STUN or Slippi service is contacted; the peer address is given.

use crate::netmatch::engine_game::EngineGame;
use crate::netmatch::NetGame;
use crate::netplay::Degraded;
use melee_core::slippi_online::{compare, Compare};
use melee_net::pad::RbInput;
use melee_net::session::{run_tick, InputSource, RbConfig, RbGame, RbSession, FIRST};
use melee_net::slippi::{pad_bytes, pad_input, Client, Note, Selections, Status, PAD_WIRE};
use melee_net::transport::{addr_parse, Transport, UdpTransport};
use std::collections::{BTreeMap, VecDeque};
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// `k`'s value in `args` (for `yougame_search`).
pub fn arg_value(args: &[String], k: &str) -> Option<String> {
    arg(args, k)
}

/// `--padgen bot[:SEED]` (MELEE_SLIPPI_NP_PADGEN=bot) in a build without the TEST-ONLY pad bot (the `pad-bot` feature
/// off, as every release): true when asked for, so the caller logs it. A numeric seed is the pad generator, as ever.
#[cfg(not(feature = "pad-bot"))]
pub fn pad_bot_asked(args: &[String]) -> bool {
    arg(args, "--padgen").is_some_and(|v| v.trim().starts_with("bot"))
}

/// Log a request for the pad bot in a build without it (it is otherwise ignored: no generated pads).
#[cfg(not(feature = "pad-bot"))]
pub fn no_pad_bot(args: &[String], tag: &str) {
    if pad_bot_asked(args) {
        eprintln!("melee: {tag}: --padgen bot: pad bot not in this build (a `--features pad-bot` test build only); ignored");
    }
}

/// [`pair`], ended early (`Err((0, "Cancelled"))`) once `stop` is set: checked on each matchmaking message (the
/// server's status every 2 s), when the search closes its connection.
pub fn pair_cancellable(args: &[String], max_s: u64, stop: &std::sync::atomic::AtomicBool) -> Result<Paired, LinkErr> {
    pair_with(args, max_s, Some(stop))
}

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned()
}

/// Session frame of online frame `f` (online frame 1 = session `FIRST`).
fn sess(f: i32) -> i32 {
    f + FIRST - 1
}
/// The Slippi-wire link is a loopback test pair (no --mm-real / --mm-lan, a loopback peer): the MELEE_SLIPPI_TEST_*
/// hooks that change a match apply only then.
pub static TEST_LOOPBACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn online(s: i32) -> i32 {
    s - FIRST + 1
}

/// The engine's side of Dolphin's `online_match_block` (`CEXISlippi::prepareOnlineMatchState`) for a 1v1: stock mode,
/// 4 stocks, the 8:00 count-down timer, items off, each port's character and color from its MATCH_SELECTIONS, the stage
/// of the first selection in port order that has one (Battlefield if none). The pause and score-UI bits are not
/// simulation. Returns the scenario string and the stage.
/// Slippi online's gameplay codes are on (`Slippi_Codes() == 2`, the online codeset) in every place that asks: the
/// offscreen-damage rule (`BrawlOffscreenDamage`: offscreen = outside the stage camera bounds, not the HUD magnifier,
/// which follows the live camera and so differed by a few frames from Slippi Dolphin: port/slippi4's 60 ms / 10 %
/// divergence), and the online code paths of ftLib and the FD background. A replay of an online game gets the same
/// value from its Game Start block (`install_replay`).
/// The online codeset's gameplay codes we have as `melee_core::codes` bits: NeutralSpawn, FreezeGlitchFix,
/// PreventWobbling, the ledge-grab limit (45), UCF 0.84 (setting the word turns off the default UCF otherwise) and
/// frozen Pokemon Stadium only when the match's `alt_stage_mode` is set: InitOnlinePlay stores MSRB_ALT_STAGE_MODE as
/// IngameCheckIfFrozen's toggle byte ("0 = unfrozen, 1 = frozen"), which returns from the stadium's think at entry. An
/// Unranked match sends 0 and its Stadium transforms (the inverted test froze ours: a HARD desync at the first
/// transformation, ~70 s in, against Slippi Dolphin).
pub fn online_codes(alt_stage_mode: u8) {
    use melee_core::codes as c;
    let frozen = if alt_stage_mode != 0 { c::FROZEN_PS } else { 0 };
    c::set_ps_freeze_at_entry(alt_stage_mode != 0);
    let w = std::env::var("MELEE_SLIPPI_ONLINE_BITS").ok().and_then(|v| u32::from_str_radix(&v, 16).ok());
    c::set_ps_camera_independent_monitor(true);
    // Reset Castle Wind, Reset Kongo Log Bridge (Slippi Recording set) and the Stadium file hooks (online set)
    c::set_slippi_stage(c::STAGE_CASTLE_WIND | c::STAGE_KONGO_LOG | c::STAGE_PS_FILES);
    c::set(w.unwrap_or(c::UCF | c::NEUTRAL_SPAWN | c::FREEZE_FIX | c::NO_WOBBLE | c::LGL | frozen), 45);
    c::set_slippi_codeset(2);
    unsafe {
        melee_fighter::platform::hook::Slippi_Codes = Some(|| 2);
        melee_fighter::hooks::SLIPPI_CODES = Some(melee_core::codes::slippi_codeset);
        melee_world::tu::grlast::ext::SLIPPI_CODES = Some(|| 2);
    }
}

/// The recovery game's starting percent per slot (`apply` after the scene boots, before its first frame).
pub fn apply_recovery_percent(r: &melee_core::slippi_online::SyncedState) {
    let r = &r.clamped();
    melee_fighter::slippi_online::set_start_seconds(r.seconds);
    for (i, f) in r.fighters.iter().enumerate() {
        melee_fighter::slippi_online::set_start_percent(i as i32, f.percent);
    }
}

/// `--recovery-in "secs;stocks,percent;..."`: this game is a desync recovery game (ranked) starting at that state.
fn recovery_in(args: &[String]) -> Option<melee_core::slippi_online::SyncedState> {
    arg(args, "--recovery-in").and_then(|a| melee_core::slippi_online::SyncedState::from_arg(&a))
}

pub const LEGAL_STAGES: [u16; 6] = melee_net::validate::SLIPPI_LEGAL_STAGES;

/// `pause_allowed`: Dolphin's match block byte 2 bit 0x8 (`disable_pausing`) is set in every mode but Direct
/// (`prepareOnlineMatchState`; Hero's slippi_online.cpp does the same). A pause the peer's game does not take is a
/// HARD desync at once (the live Unranked test of 9f552c0d5: a stray Start at online frame 1093).
pub fn online_scene(sel: &[Selections; 2], pause_allowed: bool) -> Result<(String, u16), String> {
    online_scene_from(sel, pause_allowed, None)
}

/// [`online_scene`] for a desync recovery game: `prepareOnlineMatchState` puts the synced stocks and percent into each
/// slot of the match block and the synced seconds into its timer word. (The percent is not a scene token: the caller
/// sets it before the first frame, `apply_recovery_percent`.)
pub fn online_scene_from(sel: &[Selections; 2], pause_allowed: bool, recover: Option<&melee_core::slippi_online::SyncedState>) -> Result<(String, u16), String> {
    // both players' fighters, colours, ports, teams and stage picks within the online set (one check for Direct,
    // Unranked, Ranked and the select's handoff); a refused match never builds a scene
    melee_net::validate::validate_pair(sel).map_err(|e| format!("the match selections were refused: {e}"))?;
    let stage = sel.iter().find(|s| s.is_stage_selected).map_or(0x1F, |s| s.stage_id);
    // internal stage ids (`stage=ext:N`): the legal set of Slippi's online modes (Fountain of Dreams, Pokemon Stadium,
    // Yoshi's Story, Dreamland, Battlefield, Final Destination); others are not tested on the engine
    if !LEGAL_STAGES.contains(&stage) {
        return Err(format!("stage {stage:#x} is not wired on the engine"));
    }
    let mut t = String::new();
    // a mirror match in the same costume: the second port gets shade 1 (PlayerInitData.sub_color), as Slippi Dolphin's
    // match block has it (read back from the Game Start block of its replay)
    let mirror = sel[0].character_id == sel[1].character_id && sel[0].character_color == sel[1].character_color;
    for (i, s) in sel.iter().enumerate() {
        let shade = if mirror && i == 1 { "/shade1" } else { "" };
        let stocks = recover.map_or(String::new(), |r| format!("/stocks{}", r.clamped().fighters[i].stocks.max(1)));
        t += &format!("p{}=ck:{}/human/c{}{shade}{stocks};", i + 1, s.character_id, s.character_color);
    }
    // tests against the local mock only (MELEE_SLIPPI_MM_URL): MELEE_SLIPPI_TEST_STOCKS shortens a match that must
    // end on stocks (both sides set the same); never with Slippi's servers or a real opponent
    let stocks = std::env::var("MELEE_SLIPPI_TEST_STOCKS").ok().filter(|_| std::env::var_os("MELEE_SLIPPI_MM_URL").is_some()).and_then(|v| v.parse::<u8>().ok()).filter(|n| (1..=4).contains(n)).unwrap_or(4);
    t += &format!("p3=none;p4=none;stage=ext:{stage};match=stock;stocks={stocks};minutes=8;items=off;pause={}", pause_allowed as u8);
    if let Some(r) = recover {
        t += &format!(";seconds={}", r.clamped().seconds);
    }
    Ok((t, stage))
}

/// Whether the match allows pausing: Slippi Direct only. `--pause 0|1` says it (the online select's handoff passes
/// `--slippi-pause 1` for Direct); otherwise a linked match (the select's handoff) has it off, and a `--mm` match
/// or a direct `--host|--join` peer (Direct) has it on unless `--mm-mode` is not direct.
fn pause_allowed(args: &[String], linked: bool) -> bool {
    match arg(args, "--pause").as_deref() {
        Some(v) => v.starts_with('1'),
        None => !linked && matches!(arg(args, "--mm-mode").as_deref(), None | Some("direct")),
    }
}

/// A Slippi link after matchmaking (or the given peer), the ENet connection and the MATCH_SELECTIONS exchange.
pub struct Linked {
    pub cl: Client,
    pub decider: bool,
    pub local_port: u8,
    pub remote_port: u8,
    pub by_port: [Selections; 2],
    pub rng_offset: u32,
    pub scene: String,
    pub stage: u16,
}

/// Why [`establish`] stopped: the exit code (0: the join-and-leave check left the queue on purpose) and the message.
pub type LinkErr = (u8, String);

/// Matchmaking (`--mm`) or a direct peer (`--host|--join --peer`), the connection and the selections exchange: the part
/// of a Slippi match before the scene boots, shared by `slippi-netplay` (headless) and `play --slippi-mm` (rendered).
/// Who the opponent is and how to reach them: matchmaking's answer (`--mm`), or a direct `--host|--join --peer`.
pub struct Paired {
    pub decider: bool,
    pub local_port: u8,
    pub remote_port: u8,
    pub peer: melee_net::transport::Addr,
    /// Hero's public fallback: the opponent's public address when `peer` is its LAN address (same router).
    pub fallback: Option<melee_net::transport::Addr>,
    pub bind_ip: u32,
    /// The opponent's connect code from matchmaking (empty for a direct link).
    pub opp_code: String,
    /// The netplay-port hold this search made ([`stun_and_hold`]; None: none). It owns the hold: dropping it (a
    /// matched search cancelled, a late Blend result, a timeout, any `Err` after the STUN) lets the port go, and the
    /// link lets it go explicitly ([`HoldRef::release`]) just before binding the port itself.
    pub hold: Option<HoldRef>,
}

/// The owner of one search's netplay-port hold: releases it on drop, and only while it is still that search's (a
/// newer search's hold is never closed by an older search's end). Round 3 review: `hold` was a bare number with no
/// drop, so every path that dropped a matched `Paired` leaked the socket and its keepalive thread.
#[derive(Debug)]
pub struct HoldRef(u64);
impl HoldRef {
    /// Let the hold go now (idempotent: the drop after it changes nothing).
    pub fn release(&self) {
        release_port_of(self.0);
    }
}
impl Drop for HoldRef {
    fn drop(&mut self) {
        release_port_of(self.0);
    }
}

/// Hero (slippi_net.cpp, Slippi 3.7.0): the netplay port is bound before the search and asks STUN through it, so
/// the NAT mapping the opponent will use exists and the join names it; a keepalive every 15 s holds it while queued.
/// The socket is released (the mapping stays) just before the netplay client binds the same port.
struct PortHold {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Which search made it ([`stun_and_hold`]'s number): a search that ends releases only its own hold, never a newer
    /// search's (Nov 29 review: Z, then Start at once; the old search's late end closed the new one's NAT socket).
    gen: u64,
}
/// The hold's socket closes when the hold goes, however it goes (taken by its [`HoldRef`], or replaced).
impl Drop for PortHold {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The search's hold. Host state (system heap, `SysStatic`): a plain `Mutex<Option<PortHold>>` static sits in a game
/// crate's image, which a rollback load rewinds; a hold taken or let go while a match's snapshots are alive (a late
/// search thread) would get an old `Arc` / `JoinHandle` header back, and its next drop would free it twice.
static HOLD: melee_engine::arena::SysStatic<Option<PortHold>> = melee_engine::arena::SysStatic::new(|| None);
static HOLD_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Close the netplay port search `gen` held, if that hold is still the current one (the join runs outside the lock).
fn release_port_of(gen: u64) {
    drop(HOLD.with(|g| if g.as_ref().is_some_and(|h| h.gen == gen) { g.take() } else { None }));
}

/// A hold is up (tests).
pub fn port_held() -> bool {
    HOLD.with(|g| g.is_some())
}

/// Close the netplay port the search held (no-op when none); the netplay client binds it next.
pub fn release_port() {
    drop(HOLD.with(|g| g.take()));
}

/// The start of the busy-netplay-port error ([`port_busy`]).
const PORT_BUSY: &str = "The netplay port";

/// A search error is the busy netplay port (no search can go on: the blend's YouGame side would bind the same port).
pub fn port_busy(e: &str) -> bool {
    e.starts_with(PORT_BUSY)
}

/// STUN servers for the Slippi search: `MELEE_SLIPPI_STUN` (comma-separated ip:port; loopback only on agent
/// runs), else Hero's list in a real run, none on a mock run.
fn slippi_stun_servers(real: bool) -> Vec<std::net::SocketAddr> {
    let agent = crate::agent_direct::agent_run();
    match std::env::var("MELEE_SLIPPI_STUN").ok().filter(|v| !v.is_empty()) {
        Some(v) => v.split(',').filter_map(|a| a.trim().parse::<std::net::SocketAddr>().ok()).filter(|a| !agent || a.ip().is_loopback()).collect(),
        None if real => melee_net::yougame_punch::resolve(&melee_net::yougame_punch::STUN_SERVERS),
        None => Vec::new(),
    }
}

/// Bind the netplay port and ask two STUN servers through it: (public address, NAT type). The socket is kept
/// (keepalives to the first server that answered) until [`release_port`]. `Err` when the port cannot be bound: the
/// search must not join matchmaking then (Dec 7: it joined anyway, and the opponent was handed an address no socket
/// of ours listened on).
fn stun_and_hold(bind_ip: u32, port: u16, servers: &[std::net::SocketAddr], stopped: &dyn Fn() -> bool) -> Result<(Option<std::net::SocketAddrV4>, String, Option<HoldRef>), String> {
    use melee_net::yougame_punch::stun;
    // a hold is released only by its owner (Nov 29 reviews): one still up is an older search on its way out (its
    // cancel reaches its matchmaking loop within LEAVE_POLL); wait for it rather than close it under that search
    let t = Instant::now();
    while HOLD.with(|g| g.is_some()) && t.elapsed() < Duration::from_millis(1500) && !stopped() {
        std::thread::sleep(Duration::from_millis(10));
    }
    if HOLD.with(|g| g.is_some()) {
        eprintln!("slippi: an older search still holds the netplay port; this search goes without STUN");
        return Ok((None, String::new(), None));
    }
    let sock = match std::net::UdpSocket::bind((std::net::Ipv4Addr::from(bind_ip), port)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("slippi: netplay port {port} busy before the search ({e}); not joining matchmaking");
            return Err(format!("{PORT_BUSY} {port} is in use by another program. Close it (another game or Dolphin) and search again."));
        }
    };
    let (mut a, mut b, mut used) = (None, None, None);
    for s in servers {
        if a.is_none() {
            a = stun(&sock, std::slice::from_ref(s), stopped);
            if a.is_some() {
                used = Some(*s);
            }
        } else if let Some(x) = stun(&sock, std::slice::from_ref(s), stopped) {
            b = Some(x);
            break;
        }
    }
    let answers = a.is_some() as u8 + b.is_some() as u8;
    if servers.is_empty() {
        eprintln!("slippi: STUN not asked");
    } else if answers == 0 {
        eprintln!("slippi: STUN lookup failed; the matchmaking service will use the address it observes");
    } else {
        eprintln!("slippi: STUN servers answered: {answers} of 2");
    }
    let nat = match (a, b) {
        (Some(x), Some(y)) => {
            if x == y {
                "cone"
            } else {
                "symmetric"
            }
        }
        _ => "unknown",
    };
    eprintln!("slippi: NAT type: {nat}");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let st = stop.clone();
    let thread = std::thread::spawn(move || {
        let mut last = Instant::now();
        while !st.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
            if let (Some(to), true) = (used, last.elapsed() >= Duration::from_secs(15)) {
                last = Instant::now();
                let _ = sock.send_to(&melee_net::yougame_punch::stun_request(), to);
            }
        }
        drop(sock);
    });
    let gen = HOLD_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    // the slot is free (checked above; one search at a time: slippi_css_host), so nothing is replaced here
    let old = HOLD.with(|g| g.replace(PortHold { stop, thread: Some(thread), gen }));
    drop(old);
    Ok((a, nat.to_string(), Some(HoldRef(gen))))
}

/// The matchmaking half of [`establish`]: no netplay connection yet (the online CSS holds its own, `slippi_css`).
/// The address a direct pairing (`--peer`, no `--mm`: a set's next game, `slippi_css_host::start_rematch`, or the
/// `slippi-netplay --host/--join` tests) binds its link at. A peer off this machine needs every interface (0.0.0.0): a
/// socket on 127.0.0.1 can never reach it. A loopback peer keeps the address a pairing earlier in this process chose
/// (`prev`: the set's first game, matched through Slippi's server on 0.0.0.0), else 127.0.0.1 (no Firewall prompt).
/// Nov 28 (owner, Unranked against a real player): this was always 127.0.0.1, so the rematch's `pair` moved a real-net
/// set's link onto loopback, where the spectator feed (`slippi_spectate::serve`, 127.0.0.1:51441) already held the
/// netplay port: the take-over's bind failed with os error 10048 and game 2 never started.
pub fn direct_bind_ip(peer: &melee_net::transport::Addr, prev: Option<u32>) -> u32 {
    let loopback_peer = peer.ip6 == 0 && peer.ip >> 24 == 127;
    if !loopback_peer {
        0
    } else {
        prev.unwrap_or(0x7F000001)
    }
}

pub fn pair(args: &[String], max_s: u64) -> Result<Paired, LinkErr> {
    pair_with(args, max_s, None)
}

fn pair_with(args: &[String], max_s: u64, stop: Option<&std::sync::atomic::AtomicBool>) -> Result<Paired, LinkErr> {
    let stopped = || stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::SeqCst));
    let num = |k: &str, d: i64| arg(args, k).and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
    // --mm ws://127.0.0.1:P/v1/queue: be paired through a (local mock) matchmaking server, as Slippi Dolphin is;
    // otherwise direct: --host|--join with --peer
    // --mm-real: the only way to reach a matchmaking server that is not on loopback (Slippi's own, wss://). The account
    // comes from --user-json (a COPY of a Slippi user.json in a throwaway dir); none of its fields is ever printed.
    let real = args.iter().any(|a| a == "--mm-real");
    // --mm-lan: the matchmaking mock (and so the peer) is on another machine of a private network (a WSL guest and its
    // Windows host, two LAN boxes): ws:// to a private literal IPv4, sockets bound to every interface
    let lan = !real && args.iter().any(|a| a == "--mm-lan");
    let mm_bind_ip: u32 = if real || lan { 0 } else { 0x7F000001 };
    // test hook (loopback mock only): MELEE_SLIPPI_TEST_BIND_IP=127.0.0.2 binds the set's link at another loopback
    // address than 127.0.0.1, as a real-net set's is on 0.0.0.0 (no wildcard bind: no Firewall prompt;
    // menu_rematch_three.sh --realnet-bind, with mock_mm.py --reach)
    let mm_bind_ip = match std::env::var("MELEE_SLIPPI_TEST_BIND_IP").ok().and_then(|v| v.parse::<std::net::Ipv4Addr>().ok()) {
        Some(ip) if !real && !lan && ip.is_loopback() && arg(args, "--mm").is_some() => {
            eprintln!("slippi: test bind address {ip} (MELEE_SLIPPI_TEST_BIND_IP)");
            u32::from(ip)
        }
        _ => mm_bind_ip,
    };
    let (decider, local_port, remote_port, peer, opp_code, fallback, hold) = if let Some(url) = arg(args, "--mm") {
        let mut code = arg(args, "--code").unwrap_or_else(|| "RUST#001".into());
        let (mut uid, mut play_key, mut display) = (format!("local-test-{}", code.replace('#', "-")), String::new(), arg(args, "--name").unwrap_or_else(|| "Rust".into()));
        let app_version = arg(args, "--app-version").unwrap_or_else(|| melee_net::slippi_mm::SLIPPI_SEMVER.into());
        crate::desynccap::note_app_version(&app_version);
        if real {
            let Some(path) = arg(args, "--user-json") else {
                return Err((2, format!("--mm-real needs --user-json (a copy of the account's Slippi user.json)")));
            };
            let acct = melee_core::inlimits::read_json_file(&path).ok().and_then(|t| melee_net::slippi_mm::Json::parse(&t));
            let field = |k: &str| acct.as_ref().and_then(|j| j.get(k)).and_then(|v| v.str()).map(str::to_string);
            match (field("uid"), field("playKey"), field("connectCode")) {
                (Some(u), Some(k), Some(c)) => {
                    (uid, play_key, code) = (u, k, c);
                    display = field("displayName").unwrap_or(display);
                    // Hero's version gate: the join always names this build's own version (SLIPPI_SEMVER); when the
                    // account knows a newer Slippi release, this build stays out of matchmaking instead
                    if let Err(e) = melee_net::slippi_mm::version_gate(&field("latestVersion").unwrap_or_default()) {
                        eprintln!("slippi: matchmaking blocked: a newer Slippi is out than this build speaks ({})", melee_net::slippi_mm::SLIPPI_SEMVER);
                        return Err((2, e));
                    }
                }
                _ => {
                    return Err((2, format!("--user-json: not a Slippi user.json (uid, playKey, connectCode)")));
                }
            }
        }
        let mode = match arg(args, "--mm-mode").as_deref() {
            None | Some("direct") => 2,
            // unranked: Slippi's real server (--mm-real, the join-and-leave check) or a local mock on 127.0.0.1 only
            // (`Target::Loopback` refuses any other address); never over --mm-lan
            Some("unranked") if real || !lan => 1,
            Some(m) => {
                return Err((2, format!("--mm-mode {m}: only direct, or unranked with --mm-real or a loopback mock; never ranked")));
            }
        };
        // the WebSocket service (Slippi 3.7.0, Hero's path): STUN from the netplay port first; the ENet service
        // observes the address itself
        let port0 = num("--port", 0) as u16;
        let mut lan_ip = arg(args, "--lan-ip").unwrap_or_default();
        let (reflexive, nat_type, mut hold) = if !url.starts_with("enet://") && port0 != 0 {
            let servers = slippi_stun_servers(real);
            if lan_ip.is_empty() && (real || lan) {
                // Hero's local_address_string: this machine's address towards the (first) STUN server
                lan_ip = servers.first().and_then(|s| melee_net::slippi_mm::local_ip_towards(*s)).map(|i| i.to_string()).unwrap_or_default();
            }
            if stopped() {
                return Err((0, "Cancelled".into()));
            }
            // no socket on the netplay port: never join (the server would hand the opponent our address, and
            // nothing of ours would answer on it); the search fails on the panel instead
            stun_and_hold(mm_bind_ip, port0, &servers, &stopped).map_err(|e| (1, e))?
        } else {
            (None, String::new(), None)
        };
        // cancelled during STUN: no join (the service never sees this search), the port let go (`hold` drops)
        if stopped() {
            eprintln!("melee: mm: search cancelled before the join");
            return Err((0, "Cancelled".into()));
        }
        let req = melee_net::slippi_mm::JoinRequest {
            reflexive,
            nat_type,
            uid,
            play_key,
            lan_ip,
            display_name: display,
            connect_code: code,
            mode,
            search_code: arg(args, "--search").unwrap_or_default(),
            app_version,
            port: num("--port", 0) as u16,
        };
        if req.port == 0 {
            return Err((2, format!("--mm needs --port (the netplay port the server is told)")));
        }
        // a real server's messages carry account data (uids, codes, addresses): only their type is shown
        let shown = |t: &str| {
            if real {
                let ty = melee_net::slippi_mm::Json::parse(t).and_then(|j| j.get("type").and_then(|v| v.str()).map(str::to_string));
                eprintln!("melee: mm: {} message", ty.as_deref().unwrap_or("?"));
            } else {
                eprintln!("melee: mm: {}", t.chars().take(160).collect::<String>());
            }
        };
        // --mm-leave-after-joined: close as soon as the server has accepted the join (the unranked check: never stays
        // queued long enough to be matched on purpose)
        let leave_early = args.iter().any(|a| a == "--mm-leave-after-joined");
        let leave = |t: &str| stopped() || leave_early && melee_net::slippi_mm::Json::parse(t).is_some_and(|j| j.get("type").and_then(|v| v.str()) .is_some_and(|t| t == "joined" || t == "create-ticket-resp"));
        let target = if real {
            melee_net::slippi_mm::Target::Real
        } else if lan {
            melee_net::slippi_mm::Target::Lan
        } else {
            melee_net::slippi_mm::Target::Loopback
        };
        // enet://HOST[:PORT]: the ENet matchmaking service production Slippi Dolphin 3.x speaks (mm.slippi.gg:43113);
        // ws:// / wss://: the WebSocket service of the mainline client
        let res = if let Some(server) = url.strip_prefix("enet://") {
            melee_net::slippi_mm::join_enet(server.trim_end_matches('/'), mm_bind_ip, &req, Duration::from_secs(max_s), target, shown, leave)
        } else {
            melee_net::slippi_mm::join_to(&url, &req, Duration::from_secs(max_s), target, shown, leave)
        };
        if res.is_err() {
            // this search's own hold only: a newer search (Start again after a cancel) may hold the port by now
            drop(hold.take());
        }
        let m = match res {
            Err(e) if e == "left" && stopped() => {
                eprintln!("melee: mm: search cancelled (the other pool matched first, or the player left)");
                return Err((0, "Cancelled".into()));
            }
            Err(e) if e == "left" => {
                return Err((0, format!("matchmaking: accepted (joined), left the queue at once")));
            }
            Ok(m) => m,
            Err(e) => {
                return Err((1, format!("matchmaking: {e}")));
            }
        };
        let (Some(li), Some((ri, ra, rfb))) = (m.local_index(), m.remote_addresses().into_iter().next()) else {
            return Err((1, format!("matchmaking: the match has no local or remote player")));
        };
        let Some(peer) = addr_parse(&ra, 51441) else {
            return Err((1, format!("matchmaking: bad remote address {ra}")));
        };
        if real {
            eprintln!("melee: matched: local player {li}, remote {ri}, decider {}, stages {:?}", m.is_host, m.stages);
        } else {
            eprintln!("melee: matched ({}): local player {li}, remote {ri} at {ra}, decider {}, stages {:?}", m.match_id, m.is_host, m.stages);
        }
        let opp = m.players.iter().find(|p| !p.is_local).map(|p| p.connect_code.clone()).unwrap_or_default();
        // the players' names by port (display name, else connect code) for the match's name tags (`tags_env`)
        let mut names: [String; 4] = Default::default();
        for p in &m.players {
            if let Some(n) = names.get_mut(p.port.saturating_sub(1) as usize) {
                *n = if p.display_name.trim().is_empty() { p.connect_code.clone() } else { p.display_name.clone() };
            }
        }
        std::env::set_var("MELEE_SLIPPI_MM_NAMES", names.join("\t"));
        // each player's quick-chat messages by port (unit-separated; empty: the server sent none), for the online
        // select's chat bubbles (`slippi_chat::set_link`, Hero's handle_get_player_settings)
        let mut chat: [String; 4] = Default::default();
        for p in &m.players {
            if let Some(c) = chat.get_mut(p.port.saturating_sub(1) as usize) {
                *c = p.chat_messages.join("\u{1F}");
            }
        }
        std::env::set_var("MELEE_SLIPPI_MM_CHAT", chat.join("\t"));
        // the players' Slippi identities by port (display name, connect code, uid) and the match id, for the match's
        // .slp (slp_export writes them where Slippi Dolphin's SendGameInfo does; never logged)
        let mut ids: [String; 4] = Default::default();
        for p in &m.players {
            if let Some(e) = ids.get_mut(p.port.saturating_sub(1) as usize) {
                *e = format!("{}\u{1F}{}\u{1F}{}", p.display_name, p.connect_code, p.uid);
            }
        }
        std::env::set_var("MELEE_SLIPPI_MM_IDS", ids.join("\t"));
        std::env::set_var("MELEE_SLIPPI_MATCH_ID", &m.match_id);
        let fb = rfb.and_then(|f| addr_parse(&f, 51441));
        (m.is_host, li, ri, peer, opp, fb, hold)
    } else {
        let host = args.iter().any(|a| a == "--host");
        let Some(peer) = arg(args, "--peer").and_then(|p| addr_parse(&p, 51600)) else {
            return Err((2, "usage: melee slippi-netplay (--host|--join) --port P --peer IP:PORT [--delay D] [--lag-ms N] [--loss-pct P] [--frames N] [--out CSV] [--max-seconds S]
       melee slippi-netplay --mm ws://127.0.0.1:P/v1/queue --port P [--code C] [--search C] [--char EXT] [--color N] [--stage EXT] [...]".into()));
        };
        // --local-port: the player index matchmaking gave (a link the online CSS paired; otherwise the host is 0)
        let lp: u8 = arg(args, "--local-port").and_then(|v| v.parse().ok()).filter(|&p: &u8| p < 2).unwrap_or(if host { 0 } else { 1 });
        (host, lp, 1 - lp, peer, String::new(), None, None)
    };
    let bind_ip = if arg(args, "--mm").is_some() { mm_bind_ip } else { direct_bind_ip(&peer, crate::slippi_link::bind_ip_set()) };
    crate::slippi_link::set_bind_ip(bind_ip);
    Ok(Paired { decider, local_port, remote_port, peer, fallback, bind_ip, opp_code, hold })
}

pub fn establish(args: &[String], t0: Instant, max_s: u64) -> Result<Linked, LinkErr> {
    let l = establish_inner(args, t0, max_s)?;
    // InitPause.asm ClientPause's ODB_LOCAL_PLAYER_INDEX (this side's client pause)
    melee_core::slippi_online::set_local_port(l.local_port as i8);
    crate::desynccap::set_match(crate::desynccap::MatchInfo { decider: l.decider, local_port: l.local_port, remote_port: l.remote_port, by_port: l.by_port, rng_offset: l.rng_offset, scene: l.scene.clone(), stage: l.stage });
    Ok(l)
}

fn establish_inner(args: &[String], t0: Instant, max_s: u64) -> Result<Linked, LinkErr> {
    let num = |k: &str, d: i64| arg(args, k).and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
    // --link (the online select's handoff): the select's link goes on, as one Slippi client from the select into the
    // match; no new connection (Slippi Dolphin takes none after its first link drops) and no selections sent again
    if let Some(spec) = arg(args, "--link") {
        let local_port: u8 = arg(args, "--local-port").and_then(|v| v.parse().ok()).filter(|&p: &u8| p < 2).unwrap_or(0);
        let decider = args.iter().any(|a| a == "--host");
        let (lag, loss) = (Duration::from_millis(num("--lag-ms", 0) as u64) / melee_core::dbgenv::speed(), num("--loss-pct", 0) as u32);
        let t = crate::slippi_link::take(&spec, crate::slippi_link::bind_ip(), num("--port", 0) as u16, |udp| {
            Box::new(Degraded { inner: Box::new(udp), lag, loss_pct: loss, jitter: Duration::from_millis(num("--jitter-ms", 0) as u64) / melee_core::dbgenv::speed(), rng: 0x5150_0000 ^ local_port as u32, q: VecDeque::new() })
        })
        .map_err(|e| (1, e))?;
        let tag = if decider { "decider" } else { "guest" };
        if t.cl.status != Status::Connected {
            return Err((1, format!("{tag}: the select's link was {:?} at the handoff", t.cl.status)));
        }
        let remote_port = 1 - local_port;
        let mut by_port = [t.mine; 2];
        by_port[remote_port as usize & 1] = t.theirs;
        let rng_offset = if decider { t.mine.rng_offset } else { t.theirs.rng_offset };
        let (scene, stage) = online_scene_from(&by_port, pause_allowed(args, true), recovery_in(args).as_ref()).map_err(|e| (1, format!("{e}")))?;
        eprintln!("melee: {tag}: the select's link taken over after {:.2}s, rng_offset {rng_offset:#06x}, stage {stage:#x}, scene {scene}", t0.elapsed().as_secs_f32());
        return Ok(Linked { cl: t.cl, decider, local_port, remote_port, by_port, rng_offset, scene, stage });
    }
    let Paired { decider, local_port, remote_port, peer, fallback, bind_ip, opp_code: _, hold: _ } = pair(args, max_s)?;
    release_port();
    let tag = if decider { "decider" } else { "guest" };
    let udp = match UdpTransport::open(bind_ip, num("--port", 0) as u16) {
        Ok(mut u) => {
            // arrival stamps for the displayed round trip (what each frame's poll sees is unchanged)
            if let Err(e) = u.stamp_arrivals() {
                eprintln!("melee: no arrival stamps ({e}): the ping shown includes frame-poll waits");
            }
            u
        }
        Err(e) => {
            return Err((1, format!("bind: {e}")));
        }
    };
    let tp: Box<dyn Transport> = Box::new(Degraded {
        inner: Box::new(udp),
        lag: Duration::from_millis(num("--lag-ms", 0) as u64) / melee_core::dbgenv::speed(),
        loss_pct: num("--loss-pct", 0) as u32,
        jitter: Duration::from_millis(num("--jitter-ms", 0) as u64) / melee_core::dbgenv::speed(),
        rng: 0x5150_0000 ^ local_port as u32,
        q: VecDeque::new(),
    });
    let mut cl = Client::new(tp, local_port, peer, remote_port);
    cl.set_fallback(fallback);
    cl.connect_timeout_ms = 30000;
    // connect, then exchange MATCH_SELECTIONS (the decider's rng_offset is the match's)
    let rng_offset = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(1) ^ 0x9E37_79B9) % 0xFFFF;
    // test hook (MELEE_SLIPPI_TEST_RNG_OFFSET=<hex>): a fixed offset, so a scripted loopback pair can play the same match
    // twice (the offset seeds the match's random numbers; Slippi picks it at random)
    // (loopback only, as the sibling test hooks: never with --mm-real / --mm-lan or a peer off this machine, rv29 M5)
    let test_ok = !args.iter().any(|a| a == "--mm-real" || a == "--mm-lan") && ((peer.ip6 == 0 && peer.ip >> 24 == 127) || peer.ip6 == 1);
    TEST_LOOPBACK.store(test_ok, std::sync::atomic::Ordering::Relaxed);
    let rng_offset = match std::env::var("MELEE_SLIPPI_TEST_RNG_OFFSET").ok().and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()) {
        Some(v) if test_ok => {
            eprintln!("slippi: test rng offset {:#06x} (MELEE_SLIPPI_TEST_RNG_OFFSET)", v % 0xFFFF);
            v % 0xFFFF
        }
        Some(_) => {
            eprintln!("slippi: MELEE_SLIPPI_TEST_RNG_OFFSET ignored (loopback test peers only)");
            rng_offset
        }
        None => rng_offset,
    };
    // ours: --char (external id; default Falcon on port 1, Fox on port 2), --color, --stage (external id; FD)
    let mine = Selections {
        character_id: num("--char", if local_port == 0 { 0x00 } else { 0x02 }) as u8,
        character_color: num("--color", 0) as u8,
        is_character_selected: true,
        player_idx: local_port,
        stage_id: num("--stage", 0x20) as u16,
        // --stage-unset: no stage from this side (Direct's winner: the loser's pick stands)
        is_stage_selected: !args.iter().any(|a| a == "--stage-unset"),
        rng_offset,
        ..Default::default()
    };
    let (mut sent_sel, mut remote_sel) = (false, None::<Selections>);
    let mut connected_at: Option<Instant> = None;
    while remote_sel.is_none() || !sent_sel {
        cl.poll();
        while let Some(n) = cl.next_note() {
            if let Note::Selections(s) = n {
                eprintln!("melee: {tag}: remote selections {s:?}");
                if s.is_character_selected {
                    remote_sel = Some(s);
                }
            }
        }
        if cl.status == Status::Connected && connected_at.is_none() {
            connected_at = Some(Instant::now());
        }
        // the skin exchange (skin_exchange.rs, 0xDF): our build's hello comes as the link comes up; the selections wait
        // for it a moment (250 ms at most: a stock peer sends none), so our skin message goes before them on the same
        // reliable channel and the peer has it when it has our selections
        let hello_or_waited = cl.peer_hello().is_some()
            || melee_net::slippi::our_features() & melee_net::slippi::FEAT_SKINS == 0
            || connected_at.is_some_and(|t| t.elapsed() > Duration::from_millis(250));
        if cl.status == Status::Connected && !sent_sel && hello_or_waited {
            sent_sel = true;
            let own = crate::skin_exchange::own_from_env();
            if cl.peer_is_ours(melee_net::slippi::FEAT_SKINS) && melee_net::slippi::our_features() & melee_net::slippi::FEAT_SKINS != 0 {
                crate::skin_exchange::send_ours(&mut cl, local_port, mine.character_id, mine.character_color, own.as_ref());
            } else {
                eprintln!("skins: no skin message: the peer does not announce skins (a stock, Melee Unlocked or older peer)");
            }
            cl.set_match_selections(mine);
            eprintln!("melee: {tag}: connected after {:.2}s", t0.elapsed().as_secs_f32());
        }
        if matches!(cl.status, Status::Failed | Status::Disconnected) || t0.elapsed().as_secs() > max_s {
            return Err((1, format!("{tag}: connection failed ({:?})", cl.status)));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let theirs = remote_sel.unwrap();
    let mut by_port = [mine; 2];
    by_port[remote_port as usize & 1] = theirs;
    let rng_offset = if decider { mine.rng_offset } else { theirs.rng_offset };
    let (scene, stage) = match online_scene_from(&by_port, pause_allowed(args, false), recovery_in(args).as_ref()) {
        Ok(v) => v,
        Err(e) => {
            return Err((1, format!("{e}")));
        }
    };
    eprintln!("melee: {tag}: selections exchanged, rng_offset {rng_offset:#06x}, stage {stage:#x}, scene {scene}");
    Ok(Linked { cl, decider, local_port, remote_port, by_port, rng_offset, scene, stage })
}

pub fn slippi_netplay(args: &[String]) -> ExitCode {
    let num = |k: &str, d: i64| arg(args, k).and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
    let delay = num("--delay", 2) as i32;
    let frames = num("--frames", 3600) as i32;
    let max_s = num("--max-seconds", 600) as u64;
    let t0 = Instant::now();
    let Linked { mut cl, decider, local_port, remote_port, by_port, rng_offset, scene, stage: _ } = match establish(args, t0, max_s) {
        Ok(l) => l,
        Err((c, m)) => {
            eprintln!("melee: {m}");
            return ExitCode::from(c);
        }
    };
    let tag = if decider { "decider" } else { "guest" };
    melee_core::slippi_online::enable(rng_offset);
    if std::env::var_os("MELEE_SLIPPI_NO_ONLINE_CODES").is_none() {
        online_codes(by_port.iter().map(|s| s.alt_stage_mode).max().unwrap_or(0));
    }
    // the scene load blocks this thread: keep servicing the ENet host meanwhile (Slippi's netplay thread does), or a
    // boot longer than the peer's ENet timeout (30 s) loses the link, and the peer's early pads and pings go unacked
    let boot_t = Instant::now();
    // `--slp FILE`: the match recorded live from the session's confirmed frames, as the online select's match records it
    // (own_slp_check.sh); otherwise kept in memory for a desync capture only (its inputs can be replayed).
    // `--slp-ids "NAME|CODE,NAME|CODE"`: the players' identities by port for that file (tests: fake ones only)
    {
        let iso = arg(args, "--iso").or_else(|| std::env::var("GW_ISO_VANILLA").ok());
        if let Some(i) = arg(args, "--iso") {
            std::env::set_var("GW_ISO_VANILLA", i); // the match boots this disc too (netmatch reads GW_ISO_VANILLA)
        }
        if let Some(v) = arg(args, "--slp-ids") {
            let ids: Vec<String> = v.split(',').map(|e| e.replacen('|', "\u{1F}", 1) + "\u{1F}").collect();
            std::env::set_var("MELEE_SLIPPI_IDS", ids.join("\t"));
        }
        match arg(args, "--slp") {
            Some(p) => {
                crate::slp_export::install(&p, "network", ["P1".into(), "P2".into(), "P3".into(), "P4".into()]);
                if let Some(i) = iso.as_deref() {
                    crate::slp_export::set_disc(i);
                }
                crate::slp_export::live_rollback();
            }
            None => crate::slp_export::arm_for_desync(iso.as_deref()),
        }
        // `--spectator-port N`: the Slippi broadcast of this match on 127.0.0.1:N (tests: `slp-spectate --capture`
        // records it for `slpconform --stream`); fed by the same exporter as `--slp`
        if let Some(p) = arg(args, "--spectator-port").and_then(|v| v.parse::<u16>().ok()) {
            crate::slippi_spectate::start_on(p);
        }
    }
    let booted = {
        struct Pump(*mut Client);
        // SAFETY: the main thread does not touch `cl` until the pump thread is joined (end of the scope)
        unsafe impl Send for Pump {}
        let pump = Pump(&mut cl as *mut Client);
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|sc| {
            let stop = &stop;
            sc.spawn(move || {
                let pump = pump;
                while !stop.load(std::sync::atomic::Ordering::Acquire) {
                    unsafe { (*pump.0).poll() };
                    std::thread::sleep(Duration::from_millis(2));
                }
            });
            // test hook: MELEE_NP_BOOT_DELAY_S=N makes this side's boot N seconds slower (a slow machine's scene load)
            if let Some(d) = std::env::var("MELEE_NP_BOOT_DELAY_S").ok().and_then(|v| v.parse::<u64>().ok()) {
                eprintln!("melee: {tag}: test hook: boot delayed {d} s");
                std::thread::sleep(Duration::from_secs(d));
            }
            let g = EngineGame::open_scene(args, &scene, rng_offset);
            stop.store(true, std::sync::atomic::Ordering::Release);
            g
        })
    };
    let mut game = match booted {
        Ok(g) => g,
        Err(e) => {
            eprintln!("melee: {e}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("melee: {tag}: booted in {:.2}s (link {:?})", boot_t.elapsed().as_secs_f32(), cl.status);
    if matches!(cl.status, Status::Failed | Status::Disconnected) {
        eprintln!("melee: {tag}: the peer link went down during the boot ({:?})", cl.status);
        return ExitCode::FAILURE;
    }
    for (i, s) in by_port.iter().enumerate() {
        game.slippi_chars[i] = s.character_id as u32;
    }
    if let Some(r) = recovery_in(args) {
        apply_recovery_percent(&r);
        eprintln!("melee: {tag}: desync recovery game: starting at {} (the game reads back {})", r.to_arg(), melee_fighter::slippi_online::synced_state().to_arg());
    }
    if arg(args, "--trace").is_some() {
        game.slippi_trace = Some(Default::default());
    }
    game.slippi_pre_tick();
    game.set_live(None);
    let mut s: RbSession<EngineGame> = RbSession::new(RbConfig { net: true, local_port: local_port as usize, delay, src: InputSource::Live, remote_sends_delay_frames: true, ..RbConfig::default() });
    s.scene_begin(2);
    s.set_local_port(local_port as usize);
    s.set_delay(delay);
    // the session's delay (set_delay clamps to 0..=8): the local pads, the wire and the delay frames all use it (rv36 M2)
    let delay = s.cfg.delay;
    cl.start_game();
    // test hook: MELEE_NP_LOAD_DELAY_MS=N starts this side's frames N ms late (a slower stage load, as a Slippi Dolphin
    // peer's): the link keeps polling, the peer's pads queue
    if let Some(ms) = std::env::var("MELEE_NP_LOAD_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            cl.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!("melee: {tag}: MELEE_NP_LOAD_DELAY_MS: frames start {ms} ms late");
    }

    let mut rnd: u32 = rng_offset.wrapping_mul(2654435761) ^ (local_port as u32 + 1);
    let mut last_sent = FIRST - 1;
    let late_send = std::env::var_os("MELEE_NP_LATE_SEND").is_some_and(|v| v == "1");
    let mut finals: BTreeMap<i32, u32> = BTreeMap::new();
    let (mut compared, mut soft, mut hard) = (0u32, 0u32, 0u32);
    let mut compared_upto = 0;
    // StartEngineLoop.asm's desync check: frames > 84 only; a Hard ends the game (FN_END_GAME) and stops the check
    let mut watch = melee_core::slippi_online::DesyncWatch::default();
    let mut hard_ending = false;
    let recovery = recovery_in(args);
    let mut recovery_logged = false;
    let test_soft = std::env::var("MELEE_NP_TEST_SOFT").ok().and_then(|v| {
        let mut it = v.split(':');
        Some((it.next()?.parse::<i32>().ok()?, it.next().and_then(|n| n.parse().ok()).unwrap_or(3)))
    });
    let tick = Duration::from_micros(16683) / melee_core::dbgenv::speed();
    let mut next_tick = Instant::now();
    let mut done_at: Option<Instant> = None;
    let mut ticks = 0u64;
    let mut ping_seen_us = 0i64;
    let mut ended = false;
    let mut ts = melee_net::time_sync::TimeSync::with_rule(melee_net::time_sync::slippi_rule());
    let mut forced_resims = 0u32;
    let shift = num("--script-shift", 0) as i32;
    // --padgen SEED: the session's deterministic pad generator instead of the (1800-frame) scenario script, for long matches
    let padgen = arg(args, "--padgen").and_then(|v| v.parse::<u32>().ok());
    let start_at = std::env::var("MELEE_NP_START_AT").ok().and_then(|v| v.parse::<i32>().ok());
    // this side's pad for session frame `ff`, each frame once (last_local)
    let lpi = local_port as usize;
    // --padgen bot[:SEED] (MELEE_SLIPPI_NP_PADGEN=bot): the test-only pad bot (pad_bot.rs), one pad per frame, shared by
    // this loop and the session's live sample
    #[cfg(feature = "pad-bot")]
    let bot = crate::pad_bot::for_netplay(args, local_port, remote_port, tag).map(|b| std::rc::Rc::new(std::cell::RefCell::new(crate::pad_bot::Feed::new(b, tag))));
    #[cfg(not(feature = "pad-bot"))]
    no_pad_bot(args, tag);
    let local_pad = move |ff: i32| {
        let mut i = match padgen {
            // the delay frames (online 1..=delay) are neutral, as tick_slippi and Slippi Dolphin send them (rv31)
            _ if online(ff) <= delay => melee_net::session::rb_neutral_raw(),
            #[cfg(feature = "pad-bot")]
            _ if bot.is_some() => bot.as_ref().map_or_else(melee_net::session::rb_neutral_raw, |b| b.borrow_mut().pad(ff)),
            Some(g) => melee_net::session::rb_gen(g, lpi * 2, ff),
            // a txt script from its index 0 on online delay + 1 (rv36)
            None => crate::netmatch::script_input_online(lpi, online(ff), delay, shift),
        };
        // test hook: MELEE_NP_START_AT=N holds Start (PAD_BUTTON_START 0x1000) on online frames N..N+3 (a stray
        // Start: in Unranked the match must not pause; see online_scene's pause_allowed)
        if start_at.is_some_and(|n| (n..n + 4).contains(&online(ff))) {
            i.buttons |= 0x1000;
        }
        i
    };
    let mut last_local = FIRST - 1;
    let mut first_pad = crate::netmatch::FirstPadLog::default();
    // no remote pad for this long ends the run with a report instead of a silent stall: generous until the first pad
    // (the peer may still be loading), short after it
    let first_pad_s = num("--first-pad-seconds", if !ts.hero_start() { 120 } else { melee_net::time_sync::FIRST_PAD_S as i64 }) as u64;
    let silence_s = num("--silence-seconds", if !ts.hero_start() { 10 } else { melee_net::time_sync::SILENCE_S as i64 }) as u64;
    let mut last_rx: Option<Instant> = None;
    let loop_t = Instant::now();
    let mut failed = false;
    let (mut late_sum, mut late_max) = (0u64, 0u64);
    let (mut work_t, mut work_sum, mut work_max) = (None::<Instant>, 0u64, 0u64);
    let (mut fight_max, mut fight_slow) = (0u64, 0u32);
    eprintln!("melee: {tag}: frame loop: frame {} link {:?} ping {} us (pad acks {} us); waiting for the peer's pads", online(s.current_frame()), cl.status, cl.net_ping_us(), cl.ping_us());
    loop {
        if let Some(w) = work_t {
            let us = w.elapsed().as_micros() as u64;
            work_sum += us;
            work_max = work_max.max(us);
            // the intro's scene work (the first ticks) is not a fight tick
            if ticks > 200 {
                fight_max = fight_max.max(us);
                if us > 16_000 {
                    fight_slow += 1;
                    if fight_slow <= 5 {
                        eprintln!("melee: {tag}: slow tick {us} us at online frame {}", online(s.current_frame()));
                    }
                }
            }
        }
        let now = Instant::now();
        if next_tick > now {
            std::thread::sleep(next_tick - now);
        }
        // how late this tick woke (sleep overshoot or a slow previous tick)
        let late = Instant::now().saturating_duration_since(next_tick).as_micros() as u64;
        late_sum += late;
        late_max = late_max.max(late);
        // Slippi's speed nudge: the tick period scaled by the time sync's speed (pacing only; one frame per tick)
        next_tick += ts.period(tick);
        ticks += 1;
        work_t = Some(Instant::now());
        if t0.elapsed().as_secs() > max_s {
            eprintln!("melee: {tag}: timeout at session frame {}", s.current_frame());
            break;
        }
        cl.poll();
        while let Some(n) = cl.next_note() {
            match n {
                Note::Pad { frame, pad, .. } => {
                    if last_rx.is_none() {
                        eprintln!("melee: {tag}: first remote pad (online frame {frame}) after {:.2}s in the frame loop", loop_t.elapsed().as_secs_f32());
                    }
                    last_rx = Some(Instant::now());
                    let sf = sess(frame);
                    game.slippi_bits.entry(sf).or_default()[remote_port as usize & 3] = pad[8];
                    s.submit_remote_input(remote_port as usize * 2, sf, &pad_input(&pad));
                    // a frame that ran its seed-bit mix with this port's byte still unknown (a predicted pad counts 0)
                    if game.slippi_mixed.get(&sf).is_some_and(|b| b[remote_port as usize & 3] != pad[8]) {
                        forced_resims += 1;
                        s.force_resim_from(remote_port as usize * 2, sf);
                    }
                }
                Note::Disconnected { reason } => {
                    if reason == melee_net::slippi::REASON_PEER_RESTARTED {
                        eprintln!("melee: {tag}: the peer address started a new match (its process restarted): this match is over");
                        failed = true;
                    } else {
                        eprintln!("melee: {tag}: peer disconnected (reason {reason})");
                    }
                    ended = true;
                }
                _ => {}
            }
        }
        if !ended && matches!(cl.status, Status::Failed | Status::Disconnected) {
            eprintln!("melee: {tag}: link {:?} at online frame {}", cl.status, online(s.current_frame()));
            ended = true;
            failed = true;
        }
        if !ended {
            let (since, lim) = match last_rx {
                Some(t) => (t.elapsed(), silence_s),
                None => (loop_t.elapsed(), first_pad_s),
            };
            if since > Duration::from_secs(lim) && !s.game_over && finals.keys().next_back().map_or(true, |&k| k < frames) {
                eprintln!(
                    "melee: {tag}: no pads from the peer for {} s ({}; link {:?}, ping {} us (pad acks {} us), pads received {}) at online frame {}: giving up",
                    since.as_secs(),
                    if last_rx.is_none() { "none ever" } else { "since the last" },
                    cl.status,
                    cl.net_ping_us(),
                    cl.ping_us(),
                    cl.stats.pads_received,
                    online(s.current_frame())
                );
                ended = true;
                failed = true;
            }
        }
        if ended {
            break;
        }
        // local controller: the script, known `delay` frames ahead. The first tick runs before the session's first frame
        // (current_frame() is FIRST - 1 there): from FIRST, so online 1..=delay + 1 go in and out on the first tick, as
        // Slippi Dolphin's frame 1 (rv32: at delay 0 frame 1 was lost, at delay > 0 delay + 1 went out a tick late)
        let f = s.current_frame().max(FIRST);
        // start in step: online frame 2 waits for the peer's first pad
        s.start_hold = ts.hero_start() && last_rx.is_none();
        let step = ts.step(online(f), || cl.time_offset_us());
        if step.hold > 0 {
            s.request_wait(step.hold);
        }
        let extra = step.advance as i32;
        if s.frame_input.is_none() {
            // a frame live_sample reaches before this loop did (a catch-up tick): the same pad, never a placeholder
            let lp = local_pad.clone();
            s.frame_input = Some(Box::new(move |ff| lp(ff)));
        }
        for ff in (last_local + 1).max(f)..=f + delay + extra {
            let i = local_pad(ff);
            first_pad.see(tag, online(ff), &i);
            s.submit_local_input(local_port as usize * 2, ff, &i);
            last_local = ff;
        }
        let (ckf, ck) = finals.iter().next_back().map_or((0, 0), |(a, b)| (*a, *b));
        let sent_before = last_sent;
        for ff in (last_sent + 1)..=(f + delay + extra) {
            let Some(i) = s.local_input_for_send(local_port as usize * 2, ff) else { break };
            let mut p = [0u8; PAD_WIRE];
            p[..8].copy_from_slice(&pad_bytes(&i));
            rnd ^= rnd << 13;
            rnd ^= rnd >> 17;
            rnd ^= rnd << 5;
            p[8] = rnd as u8;
            game.slippi_bits.entry(ff).or_default()[local_port as usize & 3] = p[8];
            cl.send_pad(online(ff), p, ckf, ck);
            last_sent = ff;
        }
        // a stalled tick (no new local pad) sends the unacked pads again, as Slippi Dolphin's skipped frame does
        // (`SendSlippiPad(nullptr)`): a lost newest packet is repaired by nothing else
        if last_sent == sent_before {
            cl.resend_pads();
        }
        // on the wire now, not at the next tick's poll (~16 ms later); MELEE_NP_LATE_SEND=1 keeps the old timing (A/B)
        if !late_send {
            cl.flush();
        }
        // Slippi's skip rule: well ahead of the peer, wait (only on frames that are multiples of 30)
        run_tick(&mut s, &mut game, None);
        if extra > 0 && s.current_frame() > f {
            run_tick(&mut s, &mut game, None);
        }
        // StartEngineLoop.asm ODB_IS_GAME_OVER: the GAME! screen plays out on this side's clock, without the peer's pads
        if !s.game_over && (game.slippi_over.over || cl.has_next_selections()) {
            s.game_over = true;
        }
        if recovery.is_some() && online(s.current_frame()) >= 150 && !recovery_logged {
            recovery_logged = true;
            eprintln!("melee: {tag}: desync recovery game at online frame 150: {}", melee_fighter::slippi_online::synced_state().to_arg());
        }
        // newly finalized local checksums: the session's own finality rule (the state entering the frame is final once
        // the frame before it is confirmed and no rollback below it is pending), after this tick's resimulation
        let conf = s.confirmed_frame();
        crate::slp_export::confirm(conf);
        let from = finals.keys().next_back().map_or(2, |k| k + 1); // online frame 1 is the state before any frame: never logged
        for of in from..=online(conf) + 1 {
            match game.slippi_ck.get(&of) {
                Some(&v) if s.checksum(sess(of)) != 0 => {
                    // test hook MELEE_NP_TEST_SOFT=<online frame>[:count] (default 3): this side's checksum for those frames has its
                    // high half flipped, so the peers' compare sees a Soft (the float sums agree) and never a Hard
                    let v = match test_soft {
                        Some((f0, n)) if of >= f0 && of < f0 + n => v ^ 0x0001_0000,
                        _ => v,
                    };
                    finals.insert(of, v);
                }
                _ => break,
            }
        }
        if game.halted() {
            eprintln!(
                "melee: {tag}: the match ended at online frame {} (stocks left: p1 {}, p2 {})",
                online(game.frame()),
                melee_fighter::stale::stocks(0),
                melee_fighter::stale::stocks(1)
            );
            ended = true;
        }
        // the ASM's compare: every frame both sides finalized
        // from online frame 2: frame 1 (the state before any frame) is never in `finals`, and Slippi Dolphin does send it
        for (&fr, &rv) in cl.remote_checksums.range((compared_upto + 1).max(2)..) {
            let Some(&lv) = finals.get(&fr) else { break };
            if watch.hard_at.is_some() {
                break;
            }
            compared += 1;
            compared_upto = fr;
            if watch.synced.is_none() {
                watch.set_initial(game.slippi_rec.values().next().copied().unwrap_or_default());
            }
            let earlier: Vec<u32> = finals.range(fr - 3..fr).map(|(_, &v)| v).collect();
            let stale_before = watch.stale;
            let c = watch.check_with_earlier(fr, lv, rv, &earlier, game.slippi_rec.get(&fr).copied());
            if watch.stale != stale_before {
                eprintln!("melee: {tag}: stale remote checksum at online frame {fr}: remote {rv:08x} is our checksum of an earlier frame (local {lv:08x}); not compared ({} so far)", watch.stale);
            }
            match c {
                None | Some(Compare::Same) => {}
                Some(Compare::Soft) => {
                    soft += 1;
                    crate::desynccap::on_compare(Compare::Soft, tag, fr, lv, rv, online(s.current_frame()), &s.stats, &|| crate::desynccap::bits_text(game.slippi_mixed.iter().map(|(a, b)| (*a, *b))));
                }
                Some(Compare::Hard) => {
                    hard += 1;
                    crate::desynccap::on_compare(Compare::Hard, tag, fr, lv, rv, online(s.current_frame()), &s.stats, &|| crate::desynccap::bits_text(game.slippi_mixed.iter().map(|(a, b)| (*a, *b))));
                    eprintln!("melee: {tag}: DESYNC DETECTED at online frame {fr}: local {lv:08x} remote {rv:08x}; ending the game as Slippi does (quit-out by port {local_port}, GAME! {} frames) at online frame {}", melee_core::slippi_online::END_GAME_THINK_FRAMES, online(s.current_frame()));
                    // FN_END_GAME: the match struct's end-of-game writes, repeated by the game on every frame it runs
                    game.hard_end = Some(local_port as i8);
                    hard_ending = true;
                }
            }
        }
        if cl.net_ping_us() > 0 {
            ping_seen_us = cl.net_ping_us();
        }
        if ticks % 600 == 0 {
            eprintln!("melee: {tag}: frame {} confirmed {} compared {compared} ping {} us (pad acks {} us) offset {} us rollbacks {}", online(s.current_frame()), online(conf), cl.net_ping_us(), cl.ping_us(), cl.time_offset_us(), s.stats.rollbacks);
        }
        if finals.keys().next_back().map_or(false, |&k| k >= frames) || ended {
            let t = done_at.get_or_insert_with(Instant::now);
            if t.elapsed() > Duration::from_millis(1500) || ended {
                break;
            }
        }
    }
    crate::desynccap::end_game(&|| crate::desynccap::bits_text(game.slippi_mixed.iter().map(|(a, b)| (*a, *b))));
    crate::slp_export::stop();
    crate::slippi_spectate::stop();
    let st = s.stats;
    if let Some(p) = arg(args, "--out") {
        let mut t = String::from("frame,checksum\n");
        for (f, v) in &finals {
            t += &format!("{f},{v:08X}\n");
        }
        let _ = std::fs::write(p, t);
    }
    if let (Some(p), Some(tr)) = (arg(args, "--trace"), game.slippi_trace.as_ref()) {
        // finalized frames only: pads applied in online frame F's tick, then the state after it (= Slippi's frame F checksum)
        let mut t = String::new();
        for (f, l) in tr.range(..=finals.keys().next_back().copied().unwrap_or(0)) {
            t += &format!("{f} | {l}
");
        }
        let _ = std::fs::write(p, t);
    }
    {
        // the seed-bit mix (TriggerSendInput section 11) on finalized frames: frames where a port rolled a random special
        let lastf = finals.keys().next_back().map_or(0, |&k| sess(k));
        let rolled: Vec<_> = game.slippi_mixed.range(..=lastf).collect();
        let forced = rolled.len();
        eprintln!("melee: {tag}: seed-bit rolls on {forced} finalized frames (first {:?}), forced resims {}", rolled.first().map(|(f, _)| online(**f)), forced_resims);
    }
    // `handleReportGame` (EXI_DeviceSlippi.cpp): only a RANKED game that ended on a quit-out (game end method 7: a Hard
    // desync, or an LRAS) sends its synced state to the peer, and both sides then restart the game from the merged state
    // (`GetDesyncRecoveryState`). Unranked, Direct and Teams send nothing: the next game starts from the defaults.
    // (Ranked is refused by `pair`; MELEE_NP_TEST_RANKED_RECOVERY=1 is the loopback test of this exchange.)
    if hard_ending && !failed && (arg(args, "--mm-mode").as_deref() == Some("ranked") || std::env::var_os("MELEE_NP_TEST_RANKED_RECOVERY").is_some_and(|v| v == "1")) {
        let local = watch.recovery();
        let m = melee_net::slippi::SyncedMsg { port: local_port, match_id: arg(args, "--match-id").unwrap_or_default(), game_idx: num("--game-idx", 0) as u32, tiebreak_idx: 0, state: local };
        cl.send_synced_state(m);
        eprintln!("melee: {tag}: ranked desync recovery: sent synced state {}", local.to_arg());
        let w = Instant::now();
        let merged = loop {
            cl.poll();
            match cl.recovery_state() {
                Ok(Some(m)) => break Ok(m),
                Err(e) => break Err(e.to_string()),
                Ok(None) if w.elapsed() > Duration::from_secs(10) => break Err("the peer's synced state did not arrive".to_string()),
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        match merged {
            Ok(m) => {
                eprintln!("melee: {tag}: ranked desync recovery: merged state {}", m.to_arg());
                if let Some(p) = arg(args, "--recovery-out") {
                    let _ = std::fs::write(p, m.to_arg());
                }
            }
            Err(e) => eprintln!("melee: {tag}: ranked desync recovery failed ({e}): Slippi drops the connection"),
        }
        // let the peer's own wait see our message and finish before the link closes
        let w = Instant::now();
        while w.elapsed() < Duration::from_millis(600) {
            cl.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    // read before the link closes: closing resets the peer entry's round trip to 0
    let ping_final = crate::play_net::shown_ping(cl.net_ping_us(), ping_seen_us);
    cl.disconnect(0);
    eprintln!("melee: {tag}: tick wake lateness mean {} us, max {} us over {ticks} ticks", late_sum / ticks.max(1) as u64, late_max);
    eprintln!("melee: {tag}: tick work (poll + sim + send) mean {} us, max {} us; after the first 200 ticks max {fight_max} us, {fight_slow} over 16 ms", work_sum / ticks.max(1), work_max);
    eprintln!("melee: {tag}: peer: {}", crate::desynccap::peer_build_line());
    let last = finals.keys().next_back().copied().unwrap_or(0);
    eprintln!(
        "melee: {tag}: {} final checksums (online frames 1..{last}), {compared} compared with the peer: {soft} soft, {hard} HARD desyncs; rollbacks {} (max depth {}), resim {}, stalls {} ticks in {} runs (longest {}), waits {}; start hold {} ticks; time sync ({} rule) held {} advanced {}, speed {:.4}..{:.4} ({} changes); ping {} us (pad acks {} us); pads sent {} received {}; enet resent {}",
        finals.len(), st.rollbacks, st.depth_max, st.resim, st.stall_ticks, st.stall_runs, st.stall_max, st.waits, st.start_hold, ts.rule.name(), ts.held, ts.advanced, ts.speed_min, ts.speed_max, ts.nudges, ping_final, cl.ping_us(), cl.stats.pads_sent, cl.stats.pads_received,
        cl.host.peers.iter().map(|p| p.stats_resent).sum::<u64>()
    );
    if !failed && hard == 0 && soft == 0 && compared > 0 && (last >= frames || ended) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `melee slippi-replay --trace T.txt --log engine.log [--lag N] [--drop-seed S --drop-pct P] [--out CSV]`: a
/// `slippi-netplay --trace` run replayed offline and deterministically. The scene and rng_offset come from the run's
/// log, both ports' pads and seed bytes from the trace. Without `--lag` the frames run straight (no rollback: the sim on
/// the run's final inputs); with `--lag N` the other port's pads play the remote side through the rollback session:
/// each arrives N ticks late (plus a deterministic extra delay on `--drop-pct` of them), predicted until then, so the
/// session rolls back the way a lagged peer makes it. Writes the online checksums like the live run's `--out`.
/// `--slp FILE` (straight run only): the match as a Slippi replay (`slp_export`), the engine's own .slp of the game.
pub fn slippi_replay(args: &[String]) -> ExitCode {
    let num = |k: &str, d: i64| arg(args, k).and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
    let (Some(tp), Some(lp)) = (arg(args, "--trace"), arg(args, "--log")) else {
        eprintln!("usage: melee slippi-replay --trace T --log L [--lag N] [--drop-seed S --drop-pct P] [--out CSV] [--slp FILE]");
        return ExitCode::from(2);
    };
    let log = std::fs::read_to_string(&lp).unwrap_or_default();
    let Some(line) = log.lines().find(|l| l.contains("selections exchanged, rng_offset ")) else {
        eprintln!("melee: no 'selections exchanged' line in {lp}");
        return ExitCode::from(2);
    };
    let decider = line.contains(" decider:");
    let rng_offset = u32::from_str_radix(line.split("rng_offset 0x").nth(1).unwrap_or("").split(',').next().unwrap_or(""), 16).unwrap_or(0);
    let scene = line.split("scene ").nth(1).unwrap_or("").trim().to_string();
    let chars: Vec<u32> = scene.split(';').take(2).filter_map(|t| t.split(':').nth(1)?.split('/').next()?.parse().ok()).collect();
    // trace lines: "F | btn sx sy cx cy l r bits | <port 2> | ck ..."
    let mut pads: BTreeMap<i32, [(RbInput, u8); 2]> = BTreeMap::new();
    for l in std::fs::read_to_string(&tp).unwrap_or_default().lines() {
        let f: Vec<&str> = l.split(" | ").collect();
        if f.len() < 3 {
            continue;
        }
        let Ok(fr) = f[0].parse::<i32>() else { continue };
        let pad = |t: &str| {
            let v: Vec<&str> = t.split_whitespace().collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<i32>().ok()).unwrap_or(0);
            let b = u32::from_str_radix(v.first().copied().unwrap_or("0"), 16).unwrap_or(0);
            let i = RbInput { present: 1, is_raw: 1, confirmed: 1, buttons: b, raw: [n(1) as i8, n(2) as i8, n(3) as i8, n(4) as i8], pad_l: n(5) as u8, pad_r: n(6) as u8, ..Default::default() };
            (i, u8::from_str_radix(v.get(7).copied().unwrap_or("0"), 16).unwrap_or(0))
        };
        pads.insert(fr, [pad(f[1]), pad(f[2])]);
    }
    let last = pads.keys().next_back().copied().unwrap_or(0);
    eprintln!("melee: slippi-replay: {} frames, rng_offset {rng_offset:#06x}, scene {scene}", pads.len());
    melee_core::slippi_online::enable(rng_offset);
    if std::env::var_os("MELEE_SLIPPI_NO_ONLINE_CODES").is_none() {
        online_codes(log.split("alt_stage_mode: ").nth(1).and_then(|t| t.split(|ch: char| !ch.is_ascii_digit()).next()?.parse().ok()).unwrap_or(0));
    }
    // `--slp FILE`: the straight run (no `--lag`) written as a Slippi replay, for slpcheck against Dolphin's
    let slp = arg(args, "--slp").filter(|_| arg(args, "--lag").is_none());
    if let Some(p) = &slp {
        crate::slp_export::install(p, "network", ["P1".into(), "P2".into(), "P3".into(), "P4".into()]);
    }
    let mut game = match EngineGame::open_scene(args, &scene, rng_offset) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("melee: {e}");
            return ExitCode::FAILURE;
        }
    };
    for (i, c) in chars.iter().enumerate() {
        game.slippi_chars[i] = *c;
    }
    if arg(args, "--trace-out").is_some() {
        game.slippi_trace = Some(Default::default());
    }
    let lag = arg(args, "--lag").and_then(|v| v.parse::<i32>().ok());
    let local = if decider { 0usize } else { 1 };
    let remote = 1 - local;
    for (&f, p) in &pads {
        // the remote byte is only known once its pad arrives (below); the straight run knows everything
        let rb = if lag.is_some() { 0 } else { p[remote].1 };
        let mut b = [0u8; 4];
        b[local] = p[local].1;
        b[remote] = rb;
        game.slippi_bits.insert(sess(f), b);
    }
    game.slippi_pre_tick();
    game.set_live(None);
    match lag {
        None => {
            for f in 1..=last {
                let mut inp = [None; melee_net::session::SLOTS];
                if let Some(p) = pads.get(&f) {
                    inp[0] = Some(p[0].0);
                    inp[2] = Some(p[1].0);
                }
                RbGame::run_frame(&mut game, &inp, false);
                if game.halted() {
                    break;
                }
            }
        }
        Some(lag) => {
            let delay = num("--delay", 2) as i32;
            let (dseed, dpct) = (num("--drop-seed", 1) as u32, num("--drop-pct", 0) as u32);
            // the arrival tick of each remote frame: lag ticks after it is due, more when "dropped" (resent later)
            let arrive = |f: i32| {
                let h = melee_net::session::rb_hash(dseed, f as u32, 77);
                f + lag + if h % 100 < dpct { 1 + (h >> 8) as i32 % 6 } else { 0 }
            };
            let mut by_tick: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
            for &f in pads.keys() {
                by_tick.entry(arrive(f)).or_default().push(f);
            }
            let mut s: RbSession<EngineGame> = RbSession::new(RbConfig { net: true, local_port: local, delay, src: InputSource::Live, remote_sends_delay_frames: true, ..RbConfig::default() });
            s.scene_begin(2);
            s.set_local_port(local);
            s.set_delay(delay);
            let delay = s.cfg.delay; // clamped to 0..=8 (rv36 M2)
            // a frame live_sample reaches before the loop below did: the recorded pad, never a placeholder (rv32)
            let mine: BTreeMap<i32, RbInput> = pads.iter().map(|(k, v)| (*k, v[local].0)).collect();
            s.frame_input = Some(Box::new(move |ff| mine.get(&online(ff)).copied().unwrap_or_else(melee_net::session::rb_neutral_raw)));
            let mut tick = 0;
            while online(s.current_frame()) <= last && !game.halted() && tick < last * 4 {
                tick += 1;
                // from FIRST on the first tick (current_frame() is FIRST - 1 before the first frame, rv32)
                let f = s.current_frame().max(FIRST);
                for ff in f..=f + delay {
                    if let Some(p) = pads.get(&online(ff)) {
                        s.submit_local_input(local * 2, ff, &p[local].0);
                    }
                }
                let now = tick; // arrivals by wall tick: a stalled session still receives
                let rest = by_tick.split_off(&(now + 1));
                for (_, fs) in std::mem::replace(&mut by_tick, rest) {
                    for rf in fs {
                        let (p, bits) = pads[&rf][remote];
                        game.slippi_bits.entry(sess(rf)).or_default()[remote] = bits;
                        s.submit_remote_input(remote * 2, sess(rf), &p);
                        if game.slippi_mixed.get(&sess(rf)).is_some_and(|b| b[remote] != bits) {
                            s.force_resim_from(remote * 2, sess(rf));
                        }
                    }
                }
                run_tick(&mut s, &mut game, None);
            }
            eprintln!("melee: slippi-replay: lag {lag} drop {dpct}%: rollbacks {} (max depth {}), resim {}", s.stats.rollbacks, s.stats.depth_max, s.stats.resim);
        }
    }
    if slp.is_some() {
        crate::slp_export::finish();
    }
    if let (Some(p), Some(tr)) = (arg(args, "--trace-out"), game.slippi_trace.as_ref()) {
        let t: String = tr.iter().map(|(f, l)| format!("{f} | {l}\n")).collect();
        let _ = std::fs::write(p, t);
    }
    if let Some(p) = arg(args, "--out") {
        let mut t = String::from("frame,checksum\n");
        for (f, v) in game.slippi_ck.range(2..=last + 1) {
            t += &format!("{f},{v:08X}\n");
        }
        let _ = std::fs::write(p, t);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod bind_tests {
    use super::*;
    use melee_net::transport::Addr;

    #[test]
    fn direct_bind_ip_follows_the_peer() {
        let lo = Addr::new(0x7F000001, 51441);
        let real = Addr::new(0xC0A80105, 51441);
        // a real opponent: every interface, whatever a pairing before chose (Nov 28: the rematch moved it to loopback)
        assert_eq!(direct_bind_ip(&real, Some(0x7F000001)), 0);
        assert_eq!(direct_bind_ip(&real, None), 0);
        // a loopback peer: the set's choice, else loopback (no Firewall prompt)
        assert_eq!(direct_bind_ip(&lo, Some(0)), 0);
        assert_eq!(direct_bind_ip(&lo, None), 0x7F000001);
    }

    /// The rematch's `pair` (direct branch, `slippi_css_host::start_rematch`) keeps the bind address the set's first
    /// pairing set: a real-net set (0.0.0.0) must not be rebound on 127.0.0.1, where the spectator feed holds 51441.
    #[test]
    fn direct_pair_keeps_a_real_net_bind() {
        let _g = crate::slippi_link::TEST_BIND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        crate::slippi_link::set_bind_ip(0);
        let p = pair(&a(&["--peer", "127.0.0.1:51441", "--local-port", "0", "--host"]), 1).ok().unwrap();
        assert_eq!(p.bind_ip, 0);
        assert_eq!(crate::slippi_link::bind_ip(), 0);
        let p = pair(&a(&["--peer", "203.0.113.7:51441", "--local-port", "1"]), 1).ok().unwrap();
        assert_eq!((p.bind_ip, p.local_port), (0, 1));
        crate::slippi_link::set_bind_ip(0x7F000001);
        let p = pair(&a(&["--peer", "203.0.113.7:51441", "--local-port", "1"]), 1).ok().unwrap();
        assert_eq!(p.bind_ip, 0, "a real peer is never bound on loopback");
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;
    use melee_net::transport::Addr;

    /// The hold is one per process: these tests take turns.
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn free_port() -> u16 {
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }
    fn port_free(port: u16) -> bool {
        std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok()
    }
    fn paired(hold: Option<HoldRef>) -> Paired {
        Paired { decider: false, local_port: 0, remote_port: 1, peer: Addr::new(0x7F000001, 1), fallback: None, bind_ip: 0x7F000001, opp_code: String::new(), hold }
    }

    /// Round 3 (HIGH): `Paired.hold` was a bare number, so a matched search whose `Paired` was dropped unlinked (the
    /// cancel's drain, a Blend result that lost the race, a timeout) kept the port and its keepalive thread.
    #[test]
    fn a_dropped_pairing_lets_its_port_go() {
        let _g = L.lock().unwrap_or_else(|e| e.into_inner());
        release_port();
        let port = free_port();
        let (_, _, h) = stun_and_hold(0x7F000001, port, &[], &|| false).unwrap();
        assert!(h.is_some() && port_held(), "the search holds the port");
        assert!(!port_free(port), "the hold's socket has the port");
        drop(paired(h));
        assert!(!port_held(), "a dropped pairing lets the hold go");
        assert!(port_free(port), "and the port is free again");
    }

    /// A search's end lets go of its own hold only, never a newer search's (Z, then Start at once).
    #[test]
    fn an_old_hold_never_closes_a_newer_one() {
        let _g = L.lock().unwrap_or_else(|e| e.into_inner());
        release_port();
        let (_, _, old) = stun_and_hold(0x7F000001, free_port(), &[], &|| false).unwrap();
        let old = old.expect("the old search's hold");
        old.release();
        let port = free_port();
        let (_, _, new) = stun_and_hold(0x7F000001, port, &[], &|| false).unwrap();
        assert!(new.is_some());
        drop(old); // the old search ends late
        assert!(port_held() && !port_free(port), "the newer search still holds its port");
        drop(new);
        assert!(!port_held() && port_free(port));
    }

    /// Round 3 (HIGH): every `Err` after the STUN (`pair_with`'s join failing here: no matchmaking server on the
    /// address) lets the hold go.
    #[test]
    fn a_failed_join_after_the_stun_lets_its_port_go() {
        let _g = L.lock().unwrap_or_else(|e| e.into_inner());
        release_port();
        let (mm, port) = (free_port(), free_port());
        let a: Vec<String> = ["--mm", &format!("ws://127.0.0.1:{mm}/v1/queue"), "--port", &port.to_string()].iter().map(|s| s.to_string()).collect();
        let r = pair(&a, 2);
        assert!(r.is_err(), "no server: the join fails");
        assert!(!port_held(), "the failed search's hold is gone");
        assert!(port_free(port));
    }

    /// Dec 7 (bracket strikes test): the netplay port was busy ("busy before the search; no STUN") and the search joined
    /// matchmaking anyway, so the opponent was handed an address nothing of ours listened on. A busy port fails the
    /// search before the join: the matchmaking server never hears from it.
    #[test]
    fn a_busy_netplay_port_never_joins_matchmaking() {
        let _g = L.lock().unwrap_or_else(|e| e.into_inner());
        release_port();
        let busy = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = busy.local_addr().unwrap().port();
        let mm = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        mm.set_nonblocking(true).unwrap();
        let mm_port = mm.local_addr().unwrap().port();
        let a: Vec<String> = ["--mm", &format!("ws://127.0.0.1:{mm_port}/v1/queue"), "--port", &port.to_string()].iter().map(|s| s.to_string()).collect();
        let Err((code, msg)) = pair(&a, 2) else { panic!("a busy port must fail the search") };
        assert_eq!(code, 1);
        assert!(msg.contains(&port.to_string()) && msg.contains("in use") && port_busy(&msg), "{msg}");
        std::thread::sleep(Duration::from_millis(50));
        assert!(mm.accept().is_err(), "the matchmaking server was never contacted");
        assert!(!port_held());
        drop(busy);
    }
}

/// The pad bot is a `pad-bot` feature build's only: a default build (every release) has no bot, so `--padgen bot` is
/// recognised only to be logged, and the numeric seed parse (the pad generator) falls back to none for it.
#[cfg(all(test, not(feature = "pad-bot")))]
mod no_pad_bot_tests {
    #[test]
    fn a_default_build_has_no_pad_bot() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for v in ["bot", "bot:5", " bot,3"] {
            let args = a(&["slippi-netplay", "--padgen", v]);
            assert!(super::pad_bot_asked(&args), "{v}");
            assert_eq!(super::arg(&args, "--padgen").and_then(|s| s.parse::<u32>().ok()), None, "{v}: no generated pads");
        }
        let seed = a(&["slippi-netplay", "--padgen", "7"]);
        assert!(!super::pad_bot_asked(&seed));
        assert_eq!(super::arg(&seed, "--padgen").and_then(|s| s.parse::<u32>().ok()), Some(7), "a seed still works");
        assert!(!super::pad_bot_asked(&a(&["slippi-netplay"])));
    }
}
