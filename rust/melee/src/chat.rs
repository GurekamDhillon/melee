//! Text chat, the host service: who is on the other end, the lines, the settings, the PC keyboard and the controller
//! keyboards. The bundled chat mod (rust/mods/chat) only draws what [`view`] says; everything that decides lives here.
//!
//! Behaviour follows Melee Unlocked's chat (Hero's `port/runtime/hle/chat.cpp`, GPL-2.0-or-later, 1.0.64): Y or Enter
//! opens a line to everyone, U to the team; Z + D-pad Up opens a controller's keyboard (held half a second in a match,
//! so a taunting Z never opens it); 120 characters; lines limited to 3 per 5 s out and 5 per 5 s per sender in; the
//! mute list; hidden words; settings mode (everyone / friends and Direct / off), timestamps, feed size and position,
//! chat on the select.
//!
//! Lines ride the Slippi match link only ([`melee_net::slippi::MSG_MU_CHAT`], [`pump`]), only to a peer whose build
//! said it takes chat, so a Melee Unlocked player and one of ours talk to each other. Chat never touches the game: no
//! game memory, no replay, no checksum. A controller that types reaches the game neutral (and stays neutral until its
//! buttons are let go after the keyboard closes), and keys typed into a line never reach the pads, so every machine
//! plays the same frames.
//!
//! All state is host state on the system heap ([`SysStatic`]): a rollback load never rewinds it. Threads: the select's
//! session thread, the link keeper and the game thread pump the link; the window thread hands in keys; the game thread
//! hands in pads and reads the view. One lock keeps them apart.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use melee_engine::arena::SysStatic;
use melee_net::chat_pad::{self as pad, Keyboard, Layout};
use melee_net::chat_wire::{self as wire, Message, RateLimit};
use melee_types::PADStatus;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

const KEEP: usize = 60;
const SHOWN: usize = 40;
const RECENT: usize = 12;
/// A link not pumped for this long is gone (the session ended without a word).
const LINK_STALE_MS: u64 = 2500;
/// Frames Z + D-pad Up must be held in a match before a controller's keyboard opens.
const MATCH_HOLD: u32 = 30;

// ------------------------------------------------------------------------------------------------ settings

pub const MODE_EVERYONE: i32 = 0;
pub const MODE_FRIENDS: i32 = 1;
pub const MODE_OFF: i32 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// who this player sees and writes to: everyone, friends (Direct, our ladder sets), off
    pub mode: i32,
    /// 0 off, 1 h:mm, 2 h:mm:ss
    pub timestamps: i32,
    pub hide_words: bool,
    /// 0 small, 1 normal, 2 large
    pub feed_size: i32,
    /// in a match: 0 automatic (bottom right in a 1v1), 1 bottom right, 2 side, 3 top right
    pub feed_position: i32,
    /// chat on the online select
    pub css_show: bool,
    /// the controller keyboard that opens first: 0 wheel, 1 grid
    pub pad_layout: i32,
    /// muted players: (key, name)
    pub muted: Vec<(String, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { mode: MODE_EVERYONE, timestamps: 1, hide_words: true, feed_size: 1, feed_position: 0, css_show: true, pad_layout: 0, muted: vec![] }
    }
}

fn cfg_int(key: &str, dflt: i32, lo: i32, hi: i32) -> i32 {
    crate::cfg::text(key).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(dflt).clamp(lo, hi)
}

impl Settings {
    /// From settings.cfg (`chat_*`), defaults for what is missing.
    pub fn load() -> Settings {
        let d = Settings::default();
        let muted = crate::cfg::text("chat_mute")
            .map(|v| v.split(';').filter_map(|e| e.split_once('|')).filter(|(k, _)| !k.is_empty()).map(|(k, n)| (k.to_string(), clean_name(n))).take(200).collect())
            .unwrap_or_default();
        Settings {
            mode: cfg_int("chat_mode", d.mode, 0, 2),
            timestamps: cfg_int("chat_time", d.timestamps, 0, 2),
            hide_words: cfg_int("chat_hide_words", 1, 0, 1) != 0,
            feed_size: cfg_int("chat_feed_size", d.feed_size, 0, 2),
            feed_position: cfg_int("chat_feed_pos", d.feed_position, 0, 3),
            css_show: cfg_int("chat_css_show", 1, 0, 1) != 0,
            pad_layout: cfg_int("chat_pad_layout", d.pad_layout, 0, 1),
            muted,
        }
    }
    fn mute_value(&self) -> String {
        self.muted.iter().map(|(k, n)| format!("{}|{}", k.replace(['|', ';', '\n'], ""), n.replace(['|', ';', '\n'], ""))).collect::<Vec<_>>().join(";")
    }
}

/// A settings row changed (the settings overlay's live change): `chat_*` keys only; true when it was chat's.
pub fn setting_changed(key: &str, value: &str) -> bool {
    if !key.starts_with("chat_") {
        return false;
    }
    let n = value.trim().parse::<i32>().unwrap_or(0);
    S.with(|c| {
        let s = &mut c.settings;
        match key {
            "chat_mode" => {
                s.mode = n.clamp(0, 2);
                MODE.store(s.mode, std::sync::atomic::Ordering::Relaxed);
            }
            "chat_time" => s.timestamps = n.clamp(0, 2),
            "chat_hide_words" => s.hide_words = n != 0,
            "chat_feed_size" => s.feed_size = n.clamp(0, 2),
            "chat_feed_pos" => s.feed_position = n.clamp(0, 3),
            "chat_css_show" => s.css_show = n != 0,
            "chat_pad_layout" => s.pad_layout = n.clamp(0, 1),
            _ => return false,
        }
        log(&format!("chat: setting {key} = {value}"));
        true
    })
}

fn save_setting(key: &str, value: &str) {
    let mut s = crate::cfg::open();
    s.set_str(key, value);
}

// ------------------------------------------------------------------------------------------------ state

/// The match link chat rides, as [`pump`] last saw it.
#[derive(Clone, Debug, Default)]
struct Session {
    /// changes with each new link
    serial: u32,
    local_port: u8,
    remote_port: u8,
    takes_chat: bool,
    /// Direct (our ladder sets included): people this player chose
    friendly: bool,
    local_name: String,
    remote_name: String,
    remote_key: String,
    /// the fighters picked (Slippi's character number), 0xFF none yet
    local_fighter: u8,
    remote_fighter: u8,
    last_pump: Option<Instant>,
}

#[derive(Clone, Debug)]
struct Entry {
    at: Instant,
    wall: std::time::SystemTime,
    name: String,
    key: String,
    text: String,
    port: i32,
    fighter: i32,
    team: bool,
    system: bool,
    own: bool,
}

/// One open line: the PC keyboard's or a controller's.
#[derive(Clone, Debug, Default)]
pub struct Typer {
    pub open: bool,
    /// a controller's keyboard (else the PC keyboard)
    pub pad: bool,
    pub socket: i32,
    pub team: bool,
    pub text: String,
    pub keys: Keyboard,
    /// the PC keyboard's emoji / fighter picker (Ctrl+E) and mute list (Ctrl+M)
    pub picker: bool,
    pub mute_list: bool,
}

struct Chat {
    settings: Settings,
    session: Session,
    serial: u32,
    lines: VecDeque<Entry>,
    outbox: Vec<Vec<u8>>,
    send_limit: RateLimit,
    recv_limit: BTreeMap<String, RateLimit>,
    seq: u16,
    kb: Typer,
    pads: [Typer; 4],
    prev: [pad::In; 4],
    /// after a controller's keyboard closes: neutral until its buttons are up
    guard: [bool; 4],
    held: [u32; 4],
    in_match: bool,
    on_select: bool,
    words: Option<BTreeSet<String>>,
    recent: Vec<(String, String)>,
    steps: Option<Vec<Step>>,
    available_since: Option<Instant>,
    logged_available: Option<bool>,
}

static S: SysStatic<Chat> = SysStatic::new(|| Chat {
    settings: Settings::load(),
    session: Session::default(),
    serial: 0,
    lines: VecDeque::new(),
    outbox: vec![],
    send_limit: RateLimit::sender(),
    recv_limit: BTreeMap::new(),
    seq: 0,
    kb: Typer::default(),
    pads: Default::default(),
    prev: [pad::In::default(); 4],
    guard: [false; 4],
    held: [0; 4],
    in_match: false,
    on_select: false,
    words: None,
    recent: vec![],
    steps: None,
    available_since: None,
    logged_available: None,
});

fn log(s: &str) {
    eprintln!("{s}");
}

/// Touch the state once at start (its block is made before any snapshot, so a rollback load never drops it).
/// The chat mod has asked for the view (`gd_ui_chat_view`): something draws chat. Without it (no chat mod loaded)
/// nothing is announced to a peer and no keyboard opens, so no key or pad is ever taken for a line nobody sees.
static VIEWER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The player's mode, mirrored for [`offered`] (asked from inside the service: no lock).
static MODE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(MODE_EVERYONE);

/// The online select's quick chat may send and show messages (Hero's `chat_enabled`, which reads this same switch):
/// everyone, or friends on a Direct link; never when off.
pub fn quick_chat_allowed(direct: bool) -> bool {
    match MODE.load(std::sync::atomic::Ordering::Relaxed) {
        MODE_EVERYONE => true,
        MODE_FRIENDS => direct,
        _ => false,
    }
}

/// `melee_net::slippi::CHAT_HOOK`: chat is drawn and not switched off.
fn offered() -> bool {
    VIEWER.load(std::sync::atomic::Ordering::Relaxed) && MODE.load(std::sync::atomic::Ordering::Relaxed) != MODE_OFF
}

pub fn init() {
    S.with(|c| MODE.store(c.settings.mode, std::sync::atomic::Ordering::Relaxed));
    let _ = melee_net::slippi::CHAT_HOOK.set(offered);
    let _ = melee_platform::main_loop::CHAT_KEY.set(key);
    let _ = melee_modhost::ui::CHAT_VIEW.set(encode_view);
}

fn clean_name(n: &str) -> String {
    let s: String = wire::sanitize_bytes(n.as_bytes(), 24).chars().filter(|&c| c != '|' && c != ';').collect();
    if s.is_empty() {
        "Player".into()
    } else {
        s
    }
}

impl Chat {
    fn link_up(&self) -> bool {
        self.session.last_pump.is_some_and(|t| t.elapsed().as_millis() as u64 <= LINK_STALE_MS)
    }

    /// Someone to chat with, and chat not turned off or hidden here.
    fn available(&self) -> bool {
        if self.settings.mode == MODE_OFF || !melee_net::slippi::chat_offered() {
            return false;
        }
        if !self.in_match && !(self.on_select && self.settings.css_show) && !self.on_select_results() {
            return false;
        }
        self.link_up() && self.session.takes_chat && (self.settings.mode != MODE_FRIENDS || self.session.friendly)
    }

    /// Between the match and the select (the results): the link is still up and chat goes on.
    fn on_select_results(&self) -> bool {
        !self.on_select && !self.in_match && self.link_up()
    }

    fn muted(&self, key: &str) -> bool {
        self.settings.muted.iter().any(|(k, _)| k == key)
    }

    fn add(&mut self, mut e: Entry, via: &str) {
        e.at = Instant::now();
        e.wall = std::time::SystemTime::now();
        log(&format!(
            "chat: {via}{}{} [{}] {}: {}",
            if e.team { " team" } else { "" },
            if e.own { " sent" } else if e.system { " note" } else { "" },
            if self.in_match { "match" } else { "menus" },
            if e.name.is_empty() { "-" } else { &e.name },
            e.text
        ));
        self.lines.push_back(e);
        while self.lines.len() > KEEP {
            self.lines.pop_front();
        }
    }

    fn note(&mut self, text: &str) {
        let e = Entry { at: Instant::now(), wall: std::time::SystemTime::now(), name: String::new(), key: String::new(), text: text.into(), port: -1, fighter: -1, team: false, system: true, own: false };
        self.add(e, "game");
    }

    fn note_sender(&mut self, key: &str, name: &str) {
        self.recent.retain(|r| r.0 != key);
        self.recent.insert(0, (key.into(), name.into()));
        self.recent.truncate(RECENT);
    }

    fn set_mute(&mut self, key: &str, name: &str, on: bool) {
        let m = &mut self.settings.muted;
        let at = m.iter().position(|x| x.0 == key);
        match (on, at) {
            (true, None) => m.push((key.into(), clean_name(name))),
            (false, Some(i)) => {
                m.remove(i);
            }
            _ => {}
        }
        save_setting("chat_mute", &self.settings.mute_value());
        self.note(&format!("{} {}", if on { "Muted" } else { "Unmuted" }, clean_name(name)));
    }

    fn mute_toggle_row(&mut self, row: usize) {
        if let Some((k, n)) = self.recent.get(row).cloned() {
            let on = !self.muted(&k);
            self.set_mute(&k, &n, on);
        }
    }

    /// `/mute name` and `/unmute name`, by the name the mute list shows, any case. True when it was one.
    fn command(&mut self, text: &str) -> bool {
        let (mute, who) = if let Some(w) = text.strip_prefix("/mute ") {
            (true, w)
        } else if let Some(w) = text.strip_prefix("/unmute ") {
            (false, w)
        } else {
            return false;
        };
        let low = who.to_lowercase();
        let hit = self.recent.iter().chain(self.settings.muted.iter()).find(|r| r.1.to_lowercase() == low).cloned();
        match hit {
            Some((k, n)) => self.set_mute(&k, &n, mute),
            None => self.note(&format!("Nobody called {} here", clean_name(who))),
        }
        true
    }

    fn send(&mut self, text: &str, team: bool) {
        let text = wire::sanitize(text);
        if text.is_empty() || self.command(&text) {
            return;
        }
        if !self.available() {
            self.note("Nobody here can read chat");
            return;
        }
        if !self.send_limit.allow(now_ms()) {
            let wait = self.send_limit.wait_ms(now_ms()).div_ceil(1000);
            self.note(&format!("Slow down: wait {wait} s"));
            return;
        }
        if team {
            // the Slippi match link is a 1v1: no teammate on the other end (Melee Unlocked says the same)
            self.note("Team chat is for teams matches");
        }
        self.seq = self.seq.wrapping_add(1);
        let m = Message { team: false, sender: self.session.local_port.min(wire::PORTS - 1), to: 0, seq: self.seq, text: text.clone() };
        self.outbox.push(wire::encode(&m));
        let s = &self.session;
        let e = Entry {
            at: Instant::now(),
            wall: std::time::SystemTime::now(),
            name: if s.local_name.is_empty() { "You".into() } else { s.local_name.clone() },
            key: String::new(),
            text,
            port: s.local_port as i32,
            fighter: if s.local_fighter < 26 { s.local_fighter as i32 } else { -1 },
            team: false,
            system: false,
            own: true,
        };
        self.add(e, "match");
    }

    fn words(&mut self) -> &BTreeSet<String> {
        self.words.get_or_insert_with(|| wire::parse_word_list(include_str!("chat_hidden_words.txt")))
    }

    fn receive(&mut self, b: &[u8]) {
        let Some(m) = wire::decode(b) else {
            log(&format!("chat: a match message was refused ({} bytes)", b.len()));
            return;
        };
        if self.settings.mode == MODE_OFF || (self.settings.mode == MODE_FRIENDS && !self.session.friendly) {
            return;
        }
        let s = &self.session;
        if m.sender != s.remote_port {
            log(&format!("chat: a message for port {}, who is not on this link", m.sender));
            return;
        }
        if m.to != 0 && s.local_port < wire::PORTS && m.to & (1 << s.local_port) == 0 {
            return;
        }
        if m.team {
            return; // a 1v1 has no teammate across the link
        }
        let key = if s.remote_key.is_empty() { format!("name:{}", s.remote_name) } else { s.remote_key.clone() };
        let name = clean_name(&s.remote_name);
        let fighter = if s.remote_fighter < 26 { s.remote_fighter as i32 } else { -1 };
        if self.muted(&key) {
            log("chat: a muted player's line was not shown");
            return;
        }
        if !self.recv_limit.entry(key.clone()).or_insert_with(RateLimit::receiver).allow(now_ms()) {
            log(&format!("chat: {name} is sending too fast, line not shown"));
            return;
        }
        self.note_sender(&key, &name);
        let e = Entry { at: Instant::now(), wall: std::time::SystemTime::now(), name, key, text: m.text, port: m.sender as i32, fighter, team: false, system: false, own: false };
        self.add(e, "match");
    }
}

fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

// ------------------------------------------------------------------------------------------------ the link

/// Who is on the link (the online select's session).
fn identities() -> (String, String, String, bool) {
    use melee_modes::tu::slippi_css as sc;
    let (name, code) = sc::user();
    let (opp, mode) = sc::with(|o| (o.opp_code.as_str().to_string(), o.mode));
    let local = if !name.is_empty() { name } else if !code.is_empty() { code } else { String::new() };
    let friendly = mode == melee_modes::tu::slippi_online::MODE_DIRECT;
    let remote = if opp.is_empty() { "Opponent".to_string() } else { opp.clone() };
    let key = if opp.is_empty() { String::new() } else { format!("code:{}", opp.to_ascii_uppercase()) };
    (local, remote, key, friendly)
}

/// Once each time the link is polled, wherever it is polled (the select's session, the link keeper, the match): the
/// peer's lines in, this side's lines out. Only bytes move here; nothing reaches the game.
pub fn pump(cl: &mut melee_net::slippi::Client) {
    let mut inbox = vec![];
    while let Some(m) = cl.take_mu_chat() {
        inbox.push(m);
    }
    let takes = cl.peer_takes_chat();
    let (local_port, remote_port) = (cl.local_port, cl.remote_port());
    let out = S.with(|c| {
        let fresh = !c.link_up() || c.session.local_port != local_port || c.session.remote_port != remote_port;
        if fresh {
            let (local_name, remote_name, remote_key, friendly) = identities();
            c.serial += 1;
            c.recv_limit.clear();
            c.session = Session { serial: c.serial, local_port, remote_port, takes_chat: takes, friendly, local_name, remote_name, remote_key, local_fighter: 0xFF, remote_fighter: 0xFF, last_pump: None };
            log(&format!(
                "chat: match link {}, ports {local_port}/{remote_port}, {}, the peer {}",
                c.serial,
                if friendly { "friendly" } else { "matchmaking" },
                if takes { "takes chat" } else { "has not said it takes chat (nothing is sent to it until it does)" }
            ));
        }
        if takes != c.session.takes_chat {
            log(&format!("chat: the peer {}", if takes { "takes chat" } else { "has no chat" }));
            c.session.takes_chat = takes;
        }
        c.session.last_pump = Some(Instant::now());
        for m in inbox {
            c.receive(&m);
        }
        std::mem::take(&mut c.outbox)
    });
    for m in out {
        if !cl.send_mu_chat(&m) {
            log("chat: a line was held back: the peer never said it takes chat");
        }
    }
}

/// The fighters picked (the select's lock-ins), for the stock icon before each name.
pub fn set_fighters(local: u8, remote: u8) {
    S.with(|c| {
        c.session.local_fighter = local;
        c.session.remote_fighter = remote;
    });
}

// ------------------------------------------------------------------------------------------------ scene and input

/// The Shift-JIS pair the SIS font knows an ASCII character by (`HSD_SisLib_803A67EC`'s mapping plus the fullwidth
/// punctuation `slippi_css::sis_text` uses).
fn sjis_of(c: char) -> Option<(u8, u8)> {
    let b = c as u32;
    if b > 0x7E {
        return None;
    }
    let b = b as u8;
    Some(match b {
        b' ' => (0x81, 0x40),
        b'0'..=b'9' | b'A'..=b'Z' => (0x82, b + 0x1F),
        b'a'..=b'z' => (0x82, b + 0x20),
        _ => {
            let lo = match b {
                b'.' => 0x44,
                b',' => 0x43,
                b':' => 0x46,
                b';' => 0x47,
                b'?' => 0x48,
                b'!' => 0x49,
                b'^' => 0x4F,
                b'_' => 0x51,
                b'/' => 0x5E,
                b'~' => 0x60,
                b'\'' => 0x66,
                b'"' => 0x68,
                b'(' => 0x69,
                b')' => 0x6A,
                b'[' => 0x6D,
                b']' => 0x6E,
                b'+' => 0x7B,
                b'-' => 0x7C,
                b'=' => 0x81,
                b'<' => 0x83,
                b'>' => 0x84,
                b'$' => 0x90,
                b'%' => 0x93,
                b'#' => 0x94,
                b'&' => 0x95,
                b'*' => 0x96,
                b'@' => 0x97,
                _ => return None,
            };
            (0x81, lo)
        }
    })
}

/// Hand the disc's menu font (main.dol's `HSD_SisLib_FontAtlas`, loaded by the engine's boot) to the UI atlas, once,
/// so the chat mod's `TEXT_SIS` lines are set in Melee's own letters. Read from the player's disc in this process
/// only; nothing of it is written anywhere.
fn install_font() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    use melee_runtime::tu::hsd_3A76::{lbl_8040C8C0, HSD_SisLib_8040C680, HSD_SisLib_8040CB00, HSD_SisLib_FontAtlas_COUNT};
    let p = unsafe { melee_runtime::tu::sislib_font::HSD_SisLib_FontAtlas } as *const u8;
    if p.is_null() {
        return;
    }
    DONE.store(true, std::sync::atomic::Ordering::Relaxed);
    let tiles = unsafe { std::slice::from_raw_parts(p, HSD_SisLib_FontAtlas_COUNT * 0x200) }.to_vec();
    let mut chars = vec![];
    for c in (0x20u8..0x7F).map(char::from) {
        let Some((hi, lo)) = sjis_of(c) else { continue };
        let Some(i) = (0..HSD_SisLib_FontAtlas_COUNT).find(|&i| lbl_8040C8C0[i * 2] == hi && lbl_8040C8C0[i * 2 + 1] == lo) else { continue };
        let code = u16::from_be_bytes([HSD_SisLib_8040C680[i * 2], HSD_SisLib_8040C680[i * 2 + 1]]);
        if !(0x2000..0x2000 + HSD_SisLib_FontAtlas_COUNT as u16).contains(&code) {
            continue;
        }
        let t = (code - 0x2000) as usize;
        chars.push((c, t as u16, HSD_SisLib_8040CB00[t * 2], HSD_SisLib_8040CB00[t * 2 + 1]));
    }
    log(&format!("chat: the disc's menu font: {} characters", chars.len()));
    melee_gx::ui_font::set_sis_source(melee_gx::ui_font::SisSource { tiles, chars });
}

/// Once a tick from the game loop: an online match is on, the online select is up.
pub fn set_scene(in_match: bool, on_select: bool) {
    install_font();
    S.with(|c| {
        c.in_match = in_match;
        c.on_select = on_select;
        let a = c.available();
        if c.logged_available != Some(a) {
            c.logged_available = Some(a);
            log(&format!("chat: {} ({})", if a { "available" } else { "not available" }, if in_match { "match" } else if on_select { "select" } else { "other" }));
        }
        if !a {
            for (s, t) in c.pads.iter_mut().enumerate() {
                if t.open {
                    t.open = false;
                    c.guard[s] = true;
                }
            }
            c.kb.open = false;
        }
        test_tick(c);
    });
}

fn neutral(p: &mut PADStatus) {
    let err = p.err;
    *p = PADStatus::zeroed();
    p.err = err;
}

/// The controllers as the game is about to read them (once a tick, before the UI captures and the rollback submit): a
/// controller's chord opens its keyboard, a typing controller is stepped, then reaches the game neutral; so does a
/// controller whose keyboard just closed, until its buttons are let go.
/// Returns the ports it made neutral this tick (the caller tells the early-input sampler, retail_flow.rs).
pub fn filter_pads(four: &mut [PADStatus; 4]) -> [bool; 4] {
    let mut taken = [false; 4];
    S.with(|c| {
        let can = c.available();
        for s in 0..4 {
            let p = &mut four[s];
            let now = pad::In { buttons: p.button, sx: p.stickX, sy: p.stickY, cx: p.substickX, cy: p.substickY };
            if p.err != 0 {
                if c.pads[s].open {
                    log(&format!("chat: controller {} unplugged, its keyboard closed", s + 1));
                }
                c.pads[s].open = false;
                c.guard[s] = false;
                c.prev[s] = pad::In::default();
                continue;
            }
            if c.pads[s].open && !can {
                c.pads[s].open = false;
                c.guard[s] = true;
            }
            if !c.pads[s].open {
                // not from a port the CSS quick-vault drawer owns (nucleus_drawer::port_busy)
                let both = can && now.buttons & pad::Z != 0 && now.buttons & pad::UP != 0 && !melee_modes::tu::nucleus_drawer::port_busy(s);
                c.held[s] = if both { c.held[s] + 1 } else { 0 };
                let open = if c.in_match { c.held[s] == MATCH_HOLD } else { both && pad::chord(now, c.prev[s]) };
                if open {
                    let layout = if c.settings.pad_layout == 1 { Layout::Grid } else { Layout::Wheel };
                    let mut k = Keyboard::new(layout);
                    k.begin(now);
                    k.fighters = true;
                    c.pads[s] = Typer { open: true, pad: true, socket: s as i32, keys: k, ..Default::default() };
                    log(&format!("chat: controller {} keyboard opened ({})", s + 1, if layout == Layout::Grid { "grid" } else { "wheel" }));
                }
            } else {
                let rows = c.recent.len();
                let mut t = std::mem::take(&mut c.pads[s]);
                let o = t.keys.step(now, &mut t.text, &mut t.team, rows);
                t.keys.fighters = true; // no emoji page here (no colour emoji font): L / R stay on the fighters
                if o.layout_changed {
                    c.settings.pad_layout = (t.keys.layout == Layout::Grid) as i32;
                    save_setting("chat_pad_layout", &c.settings.pad_layout.to_string());
                }
                if let Some(r) = o.mute_pick {
                    c.mute_toggle_row(r);
                }
                if o.send {
                    t.open = false;
                    let (text, team) = (t.text.clone(), t.team);
                    c.send(&text, team);
                }
                if o.close {
                    t.open = false;
                    log(&format!("chat: controller {} keyboard closed", s + 1));
                }
                if !t.open {
                    c.guard[s] = true;
                }
                c.pads[s] = t;
            }
            if c.guard[s] && !c.pads[s].open && now.buttons & 0x1F7F == 0 && now.sx.unsigned_abs() < 30 && now.sy.unsigned_abs() < 30 {
                c.guard[s] = false;
            }
            c.prev[s] = now;
            if c.pads[s].open || c.guard[s] {
                neutral(p);
                taken[s] = true;
            }
        }
    });
    taken
}

pub use melee_platform::main_loop::KeyVerdict;

/// A key from the window (before the pads see it). `text` is what it types; `bound`: the key drives a pad.
pub fn key(code: &str, down: bool, text: &str, ctrl: bool, alt: bool, bound: bool) -> KeyVerdict {
    S.with(|c| {
        if !c.kb.open {
            if !down || ctrl || alt || !c.available() {
                return KeyVerdict::Pass;
            }
            // in a match a key that drives the fighter opens nothing (Enter is Start by default)
            if bound && c.in_match {
                return KeyVerdict::Pass;
            }
            let team = match code {
                "KeyY" | "Enter" | "NumpadEnter" => false,
                "KeyU" => true,
                _ => return KeyVerdict::Pass,
            };
            c.kb = Typer { open: true, team, socket: -1, ..Default::default() };
            log(&format!("chat: keyboard line opened ({})", if team { "team" } else { "everyone" }));
            return KeyVerdict::Opened;
        }
        if code.starts_with('F') && code[1..].chars().all(|d| d.is_ascii_digit()) && code.len() > 1 {
            return KeyVerdict::Pass; // F1 (settings) and the other function keys stay the game's
        }
        if !down {
            return KeyVerdict::Pass; // a release reaches the pads: a key held as the line opened is let go there too
        }
        let kb = &mut c.kb;
        if kb.picker {
                        let count = wire::ICON_CODES.len();
            let i = &mut kb.keys.pick;
            match code {
                "ArrowLeft" => *i = (*i + count - 1) % count,
                "ArrowRight" => *i = (*i + 1) % count,
                "ArrowUp" => *i = i.saturating_sub(pad::PICKER_COLS),
                "ArrowDown" => *i = (*i + pad::PICKER_COLS).min(count - 1),
                // Hero's Tab flips to the emoji page; this build has no colour emoji font to draw them with, so the
                // picker is the fighters' (the disc's stock icons) alone
                "Tab" => {}
                "Enter" | "NumpadEnter" => {
                    let add = kb.keys.picker_text();
                    if wire::char_count(&kb.text) + wire::char_count(&add) <= wire::MAX_CHARS {
                        kb.text.push_str(&add);
                    }
                }
                "Escape" => kb.picker = false,
                "KeyE" if ctrl => kb.picker = false,
                _ => {}
            }
            return KeyVerdict::Swallow;
        }
        if kb.mute_list {
            let rows = c.recent.len();
            match code {
                "ArrowUp" => kb.keys.mute_row = kb.keys.mute_row.saturating_sub(1),
                "ArrowDown" => kb.keys.mute_row = (kb.keys.mute_row + 1).min(rows.saturating_sub(1)),
                "Enter" | "NumpadEnter" => {
                    let r = kb.keys.mute_row;
                    c.mute_toggle_row(r);
                }
                "Escape" => kb.mute_list = false,
                "KeyM" if ctrl => kb.mute_list = false,
                _ => {}
            }
            return KeyVerdict::Swallow;
        }
        match code {
            "Escape" => {
                kb.open = false;
                log("chat: keyboard line closed");
            }
            "Enter" | "NumpadEnter" => {
                kb.open = false;
                let (text, team) = (kb.text.clone(), kb.team);
                c.send(&text, team);
            }
            "Backspace" => wire::pop_char(&mut kb.text),
            "Tab" => kb.team = !kb.team,
            "KeyE" if ctrl => {
                kb.picker = true;
                kb.keys.fighters = true;
                kb.keys.pick = 0;
            }
            "KeyM" if ctrl => {
                kb.mute_list = true;
                kb.keys.mute_row = 0;
            }
            "KeyV" if ctrl => {
                // Ctrl+V: the clipboard's text into the open line, cleaned as a sent line is (wire::sanitize), up to
                // the line's limit
                for ch in wire::sanitize(&clipboard_text()).chars() {
                    if wire::char_count(&kb.text) >= wire::MAX_CHARS {
                        break;
                    }
                    kb.text.push(ch);
                }
            }
            _ if !ctrl && !alt => {
                for ch in text.chars() {
                    if wire::hidden(ch as u32) || wire::char_count(&kb.text) >= wire::MAX_CHARS {
                        continue;
                    }
                    kb.text.push(ch);
                }
            }
            _ => {}
        }
        KeyVerdict::Swallow
    })
}

/// The system clipboard's text (empty: none, or no clipboard). egui-winit's clipboard: Windows, X11 and, through
/// arboard's fallback, XWayland.
fn clipboard_text() -> String {
    let t = egui_winit::clipboard::Clipboard::new(None).get().unwrap_or_default();
    // a paste is one line: line breaks become spaces before sanitize drops the rest
    t.replace(['\r', '\n'], " ")
}

/// A paste (Ctrl+V) into the open line.
pub fn paste(s: &str) {
    S.with(|c| {
        if !c.kb.open {
            return;
        }
        for ch in wire::sanitize(s).chars() {
            if wire::char_count(&c.kb.text) >= wire::MAX_CHARS {
                break;
            }
            c.kb.text.push(ch);
        }
    });
}

/// A controller socket (0-3) has its keyboard open (bit per socket).
pub fn typing_ports() -> u32 {
    S.with(|c| c.pads.iter().enumerate().filter(|(_, t)| t.open).fold(0, |m, (s, _)| m | 1 << s))
}

// ------------------------------------------------------------------------------------------------ the view

/// One line as drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub time: String,
    pub name: String,
    /// the name's colour: the port's (0 red, 1 blue, 2 yellow, 3 green), -1 grey
    pub colour: i32,
    pub fighter: i32,
    pub text: String,
    pub system: bool,
    pub own: bool,
    pub age_ms: u32,
}

/// Everything the chat mod draws.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub available: bool,
    pub in_match: bool,
    pub on_select: bool,
    pub settings: Option<Settings>,
    pub lines: Vec<Line>,
    pub typers: Vec<Typer>,
    pub mute_names: Vec<(String, bool)>,
}

fn time_text(t: std::time::SystemTime, mode: i32) -> String {
    if mode == 0 {
        return String::new();
    }
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + local_offset_s();
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    if mode == 2 {
        format!("{h12}:{m:02}:{s:02}")
    } else {
        format!("{h12}:{m:02}")
    }
}

/// The local time zone's offset from UTC (seconds), Windows only; 0 elsewhere.
fn local_offset_s() -> i64 {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Tzi {
            bias: i32,
            _rest: [u8; 168],
        }
        extern "system" {
            fn GetTimeZoneInformation(t: *mut Tzi) -> u32;
        }
        let mut t = Tzi { bias: 0, _rest: [0; 168] };
        // TIME_ZONE_ID_DAYLIGHT (2): the daylight bias applies on top (at offset 168 of the struct)
        let r = unsafe { GetTimeZoneInformation(&mut t) };
        let daylight = if r == 2 { i32::from_le_bytes(t._rest[164..168].try_into().unwrap_or([0; 4])) } else { 0 };
        -((t.bias + daylight) as i64) * 60
    }
    #[cfg(not(windows))]
    0
}

pub fn view() -> View {
    S.with(|c| {
        let mut v = View { available: c.available(), in_match: c.in_match, on_select: c.on_select, settings: Some(c.settings.clone()), ..Default::default() };
        let hide = c.settings.hide_words;
        let ts = c.settings.timestamps;
        let first = c.lines.len().saturating_sub(SHOWN);
        let shown: Vec<Entry> = c.lines.iter().skip(first).filter(|e| e.own || e.system || e.key.is_empty() || !c.muted(&e.key)).cloned().collect();
        for e in shown {
            let text = if hide && !e.system { wire::mask_words(&e.text, c.words()) } else { e.text.clone() };
            v.lines.push(Line {
                time: time_text(e.wall, ts),
                name: e.name.clone(),
                colour: if e.port >= 0 { e.port % 4 } else { -1 },
                fighter: e.fighter,
                text,
                system: e.system,
                own: e.own,
                age_ms: e.at.elapsed().as_millis().min(u32::MAX as u128) as u32,
            });
        }
        if c.kb.open {
            v.typers.push(c.kb.clone());
        }
        v.typers.extend(c.pads.iter().filter(|t| t.open).cloned());
        v.mute_names = c.recent.iter().map(|(k, n)| (n.clone(), c.muted(k))).collect();
        v
    })
}

/// The view as the chat mod reads it (`gd_ui_chat_view`), little-endian. Strings are a u16 length and UTF-8 bytes.
///
/// header: u8 version 1; u8 flags (1 available, 2 in a match, 4 on the online select, 8 chat on the select,
/// 16 timestamps); u8 feed size; u8 feed position; u8 lines; u8 typers.
/// line: u32 age ms; i8 name colour; u8 flags (1 system, 2 own); str time; str name; u8 pieces, each u8 kind (0 text
/// + str, 1 a fighter's stock icon + u8 kind).
/// typer: u8 flags (1 a controller's, 2 team, 4 caps, 8 symbols); i8 port; u8 page (0 the line alone, 1 wheel,
/// 2 grid, 3 fighter picker, 4 mute list); u8 selected (255 none); str text; u8 cells, each u8 mark (picker: the
/// fighter's kind; mute list: 1 muted) + str label; u8 words, each str.
pub fn encode_view(out: &mut Vec<u8>) {
    fn put_str(out: &mut Vec<u8>, s: &str) {
        let b = &s.as_bytes()[..s.len().min(1000)];
        out.extend_from_slice(&(b.len() as u16).to_le_bytes());
        out.extend_from_slice(b);
    }
    if !VIEWER.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log("chat: the chat mod draws chat");
    }
    let v = view();
    let st = v.settings.clone().unwrap_or_default();
    let mut flags = 0u8;
    for (bit, on) in [(1, v.available), (2, v.in_match), (4, v.on_select), (8, st.css_show), (16, st.timestamps != 0)] {
        if on {
            flags |= bit;
        }
    }
    let lines = &v.lines[v.lines.len().saturating_sub(255)..];
    out.extend_from_slice(&[1, flags, st.feed_size as u8, st.feed_position as u8, lines.len() as u8, v.typers.len().min(5) as u8]);
    for l in lines {
        out.extend_from_slice(&l.age_ms.to_le_bytes());
        out.push(l.colour as i8 as u8);
        out.push(l.system as u8 | (l.own as u8) << 1);
        put_str(out, &l.time);
        put_str(out, &l.name);
        let ps = if l.system { vec![wire::Piece::Text(&l.text)] } else { wire::pieces(&l.text) };
        let ps = &ps[..ps.len().min(255)];
        out.push(ps.len() as u8);
        for p in ps {
            match p {
                wire::Piece::Text(t) => {
                    out.push(0);
                    put_str(out, t);
                }
                wire::Piece::Icon(k) => out.extend_from_slice(&[1, *k]),
            }
        }
    }
    for t in v.typers.iter().take(5) {
        let k = &t.keys;
        let mut f = 0u8;
        for (bit, on) in [(1, t.pad), (2, t.team), (4, k.caps), (8, k.symbols)] {
            if on {
                f |= bit;
            }
        }
        let (page, sel, cells): (u8, u8, Vec<(u8, String)>) = if t.picker || (t.pad && k.page == pad::Page::Picker) {
            (3, k.pick as u8, wire::ICON_CODES.iter().map(|&(n, ck)| (ck, format!(":{n}:"))).collect())
        } else if t.mute_list || (t.pad && k.page == pad::Page::Mute) {
            (4, k.mute_row as u8, v.mute_names.iter().map(|(n, m)| (*m as u8, n.clone())).collect())
        } else if !t.pad {
            (0, 255, vec![])
        } else if k.layout == Layout::Wheel {
            let set = if k.symbols { pad::PETALS_SYM } else { pad::PETALS };
            (1, k.petal.map_or(255, |p| p as u8), set.iter().map(|p| (0, p.to_string())).collect())
        } else {
            let set = if k.symbols { pad::GRID_SYM } else { pad::GRID };
            (2, (k.row * pad::GRID_COLS + k.col) as u8, set.iter().flat_map(|r| r.chars()).map(|c| (0, c.to_string())).collect())
        };
        out.extend_from_slice(&[f, t.socket as i8 as u8, page, sel]);
        put_str(out, &t.text);
        let cells = &cells[..cells.len().min(255)];
        out.push(cells.len() as u8);
        for (m, l) in cells {
            out.push(*m);
            put_str(out, l);
        }
        let words = if t.pad && page <= 2 { pad::word_bar(&t.text) } else { vec![] };
        out.push(words.len() as u8);
        for w in words {
            put_str(out, w);
        }
    }
}

// ------------------------------------------------------------------------------------------------ tests

#[derive(Clone, Debug)]
struct Step {
    at: f64,
    what: String,
    text: String,
    done: bool,
}

/// `MELEE_TEST_CHAT` (builds without real-net only): steps split by `;` or `|`, `<seconds after chat could first be
/// used>:<what>[:<text>]`; what = `say` (the keyboard path's send), `team` (a team line), `keys` (the line opened with
/// the text, then sent as Enter sends it), `open` (the line left open with the text, for captures), `burst` (five lines
/// at once: the limit), `mute` (mutes the opponent), `pad` / `padgrid` (controller 1's keyboard opened with the text,
/// for captures). Every line shown is logged (`chat: ...`).
fn test_tick(c: &mut Chat) {
    if c.steps.is_none() {
        #[cfg(feature = "real-net")]
        let v: Option<String> = None;
        #[cfg(not(feature = "real-net"))]
        let v = std::env::var("MELEE_TEST_CHAT").ok();
        let steps: Vec<Step> = v
            .unwrap_or_default()
            .split([';', '|'])
            .filter_map(|p| {
                let mut it = p.splitn(3, ':');
                let at = it.next()?.trim().parse().ok()?;
                let what = it.next()?.to_string();
                Some(Step { at, what, text: it.next().unwrap_or("").to_string(), done: false })
            })
            .collect();
        if !steps.is_empty() {
            log(&format!("chat: test steps {}", steps.len()));
        }
        c.steps = Some(steps);
    }
    if c.steps.as_ref().is_none_or(|s| s.is_empty()) {
        return;
    }
    if !c.available() {
        c.available_since = None;
        return;
    }
    let since = *c.available_since.get_or_insert_with(Instant::now);
    let t = since.elapsed().as_secs_f64();
    let mut steps = c.steps.take().unwrap_or_default();
    for s in steps.iter_mut().filter(|s| !s.done && t >= s.at) {
        s.done = true;
        log(&format!("chat: test step {} at {t:.1} s", s.what));
        match s.what.as_str() {
            "say" => c.send(&s.text, false),
            "team" => c.send(&s.text, true),
            "burst" => {
                for k in 1..=5 {
                    c.send(&format!("{} {k}", s.text), false);
                }
            }
            "mute" => {
                let (k, n) = (if c.session.remote_key.is_empty() { format!("name:{}", c.session.remote_name) } else { c.session.remote_key.clone() }, c.session.remote_name.clone());
                c.set_mute(&k, &n, true);
            }
            "open" | "keys" => {
                c.kb = Typer { open: true, socket: -1, text: wire::sanitize(&s.text), ..Default::default() };
                log("chat: keyboard line opened (everyone)");
                if s.what == "keys" {
                    let text = c.kb.text.clone();
                    c.kb.open = false;
                    c.send(&text, false);
                }
            }
            // a controller's keyboard opened on port 1 as if by Z + D-pad Up, with `text` typed (captures; the
            // pad then reaches the game neutral until the keyboard closes)
            "pad" | "padgrid" => {
                let layout = if s.what == "padgrid" { Layout::Grid } else { Layout::Wheel };
                let mut k = Keyboard::new(layout);
                k.fighters = true;
                c.pads[0] = Typer { open: true, pad: true, socket: 0, keys: k, text: wire::sanitize(&s.text), ..Default::default() };
                log("chat: controller 1 keyboard opened (test)");
            }
            _ => log(&format!("chat: test step {} unknown", s.what)),
        }
    }
    c.steps = Some(steps);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(13 * 3600 + 5 * 60 + 9);
        let off = local_offset_s();
        let t = t - std::time::Duration::from_secs(off.max(0) as u64) + std::time::Duration::from_secs((-off).max(0) as u64);
        assert_eq!(time_text(t, 1), "1:05");
        assert_eq!(time_text(t, 2), "1:05:09");
        assert_eq!(time_text(t, 0), "");
    }

    #[test]
    fn names() {
        assert_eq!(clean_name("  a|b\u{202E} "), "ab");
        assert_eq!(clean_name("\u{0}"), "Player");
    }
}
