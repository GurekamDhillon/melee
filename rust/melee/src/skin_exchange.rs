//! The online skin exchange beside Slippi (skins everywhere, plan Task 9, with amendments A1, A2, A7 §4): two of our
//! builds tell each other which Nucleus skin their player shows (0xDF, `melee_net::slippi::SkinsMsg`, behind hello
//! feature bit 6). A stock Slippi Dolphin or Melee Unlocked peer never gets one and never sends one: its match is the
//! retail match it always was. Presentation only: the Slippi wire's colour is the skin's retail `like` colour, and
//! nothing here reaches the sim, a checksum or the .slp events.
//!
//! What a peer's skin does here ([`decide`]): shown when this install has it (the same SHA-256, partner included);
//! fetched when it is not installed and on the site's approved list (A7 §4) or one of our own outfits: this match shows
//! the retail colour, the next one the skin; otherwise the retail colour. Every port that stays retail logs why. A mix
//! of our own outfits (wardrobe/) is told by its pieces, and the other side puts it together itself.
//!
//! The approved list sits behind [`Approved`]: [`ApprovedList`] parses the §4 document, [`fetch_approved`] is the real
//! `GET /ladder/api/skins/approved` (public; tested against a loopback mock; wired into the game once the site serves
//! it), and the runtime reads the cached copy (`<mods>/.skins/approved.json`) or, in test builds,
//! `MELEE_SKIN_APPROVED_TEST=<file>`.
use crate::cosmetics_import::Json;
use crate::nucleus::install::subdirs;
use crate::skin_store::Store;
use crate::{stage_looks, wardrobe};
use melee_engine::skins_host::{self, PartnerSource, SkinSource};
use melee_modes::tu::wardrobe::TABLE;
use melee_net::slippi::{SkinWireId, SkinsMsg};

// ---- the approved list (A7 §4) ----

/// One entry of the site's approved list.
#[derive(Clone, Debug, PartialEq)]
pub struct ApprovedEntry {
    pub source: SkinSource,
    pub character: u8,
    pub colour: u8,
    pub title: String,
    pub author: String,
    pub page_url: String,
    pub seed: bool,
}

/// `{"v":1,"list_version":N,"skins":[...]}`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApprovedList {
    pub list_version: i64,
    pub skins: Vec<ApprovedEntry>,
}

/// Skins that must not be installed, offered, equipped or fetched, whatever list names them: (SHA-256 hex of the
/// main file, why). Checked by the conversion of old skins (cosmetics_convert.rs), the seed run (skin_seed.rs) and the exchange
/// ([`decide`], [`ApprovedList::approves`]).
pub const BLOCKED: &[(&str, &str)] = &[
    // post 17331 file 15904 (Donkey Kong, "Custom Funky Kong Costume with CSPs", colour 0): reproducibly aborts the
    // game at about tick 3038 of an items replay, a render assertion at pobj.rs:315 (`envelopemtx` null); found by
    // the skins-judge-v4 lane, Dec 13, a crash lane is on it. Remove this row once that fix lands.
    ("37f5d409832a55785ce2d46259a02f9fbc0272707bc832f25aa9b69d7029088d", "aborts the game in a match (pobj envelopemtx null)"),
    #[cfg(test)]
    ("a1848119fa6e49df55351f51779b5e784dce4c13805a8bb11d740c2b0749edc6", "nucleus/install.rs, a_blocked_skin_is_not_installed"),
];

/// The mod folders (skin_store::mod_id) the blocked skins install as: main.rs leaves them out of the skin registry, so
/// one installed before it was blocked cannot be worn (X / Y on the door) either, whether Nucleus or this machine made it.
pub fn blocked_mod_ids() -> Vec<String> {
    BLOCKED.iter().flat_map(|b| ["nucleus", "local"].map(|from| format!("skins-{from}-{}", &b.0[..16]))).collect()
}

/// Why `src` is blocked, if it is (its main file's hash is in [`BLOCKED`]).
pub fn blocked(src: &SkinSource) -> Option<&'static str> {
    blocked_in(BLOCKED, src)
}

pub fn blocked_in(list: &[(&'static str, &'static str)], src: &SkinSource) -> Option<&'static str> {
    let h = src.hex();
    list.iter().find(|b| b.0.eq_ignore_ascii_case(&h)).map(|b| b.1)
}

/// Whether a skin may be fetched for an opponent (the exchange asks by SHA-256, partner included), and as what: which post
/// that is from isn't up to the opponent.
pub trait Approved {
    fn approves(&self, src: &SkinSource) -> Option<SkinSource>;
}

/// The same files.
fn same_files(a: &SkinSource, b: &SkinSource) -> bool {
    a.sha256 == b.sha256 && a.partner.map(|p| p.sha256) == b.partner.map(|p| p.sha256)
}

impl Approved for ApprovedList {
    fn approves(&self, src: &SkinSource) -> Option<SkinSource> {
        self.skins.iter().map(|e| e.source).find(|s| same_files(s, src) && blocked(s).is_none())
    }
}

/// Nothing approved (no list yet: the site does not serve one, or it could not be had).
pub struct NoneApproved;
impl Approved for NoneApproved {
    fn approves(&self, _: &SkinSource) -> Option<SkinSource> {
        None
    }
}

impl ApprovedList {
    /// Parse the §4 document strictly: `v` 1, every entry well formed (the partner pair both null or both set), or an
    /// error naming the first bad entry.
    pub fn parse(text: &str) -> Result<ApprovedList, String> {
        let j = Json::parse(text)?;
        if !matches!(j.get("v"), Some(Json::Num(n)) if *n == 1.0) {
            return Err("approved list: \"v\" must be 1".into());
        }
        let list_version = match j.get("list_version") {
            Some(Json::Num(n)) if *n >= 0.0 && n.fract() == 0.0 => *n as i64,
            _ => return Err("approved list: \"list_version\" must be a whole number".into()),
        };
        let Some(Json::Arr(a)) = j.get("skins") else { return Err("approved list: \"skins\" must be an array".into()) };
        let mut skins = Vec::new();
        for (i, e) in a.iter().enumerate() {
            let num = |k: &str, lo: f64, hi: f64| match e.get(k) {
                Some(Json::Num(n)) if *n >= lo && *n <= hi && n.fract() == 0.0 => Ok(*n),
                _ => Err(format!("approved list: skins[{i}].{k} must be a whole number {lo}..{hi}")),
            };
            let hash = |k: &str| e.get(k).and_then(Json::str).and_then(SkinSource::parse_hex).ok_or_else(|| format!("approved list: skins[{i}].{k} must be 64 hex digits"));
            let partner = match (e.get("partner_file"), e.get("partner_sha256")) {
                (None | Some(Json::Null), None | Some(Json::Null)) => None,
                (Some(Json::Num(_)), Some(Json::Str(_))) => Some(PartnerSource { nucleus_file: num("partner_file", 1.0, 9.0e15)? as i64, sha256: hash("partner_sha256")? }),
                _ => return Err(format!("approved list: skins[{i}].partner_file and partner_sha256 go together")),
            };
            let s = |k: &str| e.get(k).and_then(Json::str).unwrap_or("").to_string();
            skins.push(ApprovedEntry {
                source: SkinSource { nucleus_mod: num("nucleus_mod", 1.0, 9.0e15)? as i64, nucleus_file: num("nucleus_file", 1.0, 9.0e15)? as i64, sha256: hash("sha256")?, partner },
                character: num("character", 0.0, 255.0)? as u8,
                colour: num("colour", 0.0, 255.0)? as u8,
                title: s("title"),
                author: s("author"),
                page_url: s("page_url"),
                seed: e.get("seed").is_some_and(Json::truthy),
            });
        }
        Ok(ApprovedList { list_version, skins })
    }
}

/// The real `GET /ladder/api/skins/approved` (public, no token): the list, parsed. Off the game thread only.
pub fn fetch_approved(base: &crate::ladder_api::Base) -> Result<ApprovedList, String> {
    let (status, body) = crate::ladder_api::get_text(base, "/ladder/api/skins/approved")?;
    if status != 200 {
        return Err(format!("approved list: HTTP {status}"));
    }
    ApprovedList::parse(&body)
}

/// The approved list the exchange reads now: `MELEE_SKIN_APPROVED_TEST=<file>` in test builds, else the cached copy
/// `<mods>/.skins/approved.json` (written by the client once the site serves it), else none approved.
pub fn approved_now(mods: Option<&std::path::Path>) -> Box<dyn Approved> {
    #[cfg(not(feature = "real-net"))]
    if let Some(p) = std::env::var_os("MELEE_SKIN_APPROVED_TEST") {
        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| ApprovedList::parse(&t)) {
            Ok(l) => return Box::new(l),
            Err(e) => eprintln!("skins: MELEE_SKIN_APPROVED_TEST: {e}"),
        }
    }
    let cached = mods.map(|m| m.join(".skins").join("approved.json")).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| ApprovedList::parse(&t).ok());
    match cached {
        Some(l) => Box::new(l),
        None => Box::new(NoneApproved),
    }
}

// ---- the decision ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// installed here: shown this match
    Show,
    /// approved, not installed: this is fetched after the match (this one: the retail colour)
    FetchThenShow(SkinSource),
    /// not installed and not approved (or no skin): the retail colour
    Standard,
}

/// One of our own outfits, as the wardrobe's table has it: it needs no place on the approved list.
fn ours(src: &SkinSource) -> Option<SkinSource> {
    TABLE.by_sha(&src.sha256).and_then(|o| wardrobe::source(o.line, o.fighter)).filter(|s| same_files(s, src))
}

/// The decision for a peer's skin message.
pub fn decide(msg: &SkinsMsg, installed: &dyn Fn(&SkinSource) -> bool, approved: &dyn Approved) -> Decision {
    let Some(src) = msg.skin.map(source_of) else { return Decision::Standard };
    if src.is_local() || !src.ids_ok() || blocked(&src).is_some() {
        return Decision::Standard;
    }
    if installed(&src) {
        return Decision::Show;
    }
    approved.approves(&src).or_else(|| ours(&src)).map_or(Decision::Standard, Decision::FetchThenShow)
}

pub fn source_of(w: SkinWireId) -> SkinSource {
    SkinSource {
        nucleus_mod: w.nucleus_mod as i64,
        nucleus_file: w.nucleus_file as i64,
        sha256: w.sha256,
        partner: w.partner.map(|(f, h)| PartnerSource { nucleus_file: f as i64, sha256: h }),
    }
}

pub fn wire_of(s: &SkinSource) -> SkinWireId {
    SkinWireId {
        nucleus_mod: s.nucleus_mod.clamp(0, u32::MAX as i64) as u32,
        nucleus_file: s.nucleus_file.clamp(0, u32::MAX as i64) as u32,
        sha256: s.sha256,
        partner: s.partner.map(|p| (p.nucleus_file.clamp(0, u32::MAX as i64) as u32, p.sha256)),
    }
}

// ---- the select and the match ----

/// The handoff of the local player's own skin from the select to the match (`MELEE_SLIPPI_OWN_SKIN`:
/// `mod:file:sha[:pfile:psha]`), as the select hands over its other match facts in the environment.
pub const OWN_SKIN_ENV: &str = "MELEE_SLIPPI_OWN_SKIN";

pub fn own_to_env(s: Option<&SkinSource>) {
    // SAFETY: the select's thread, before the match starts (as MELEE_SLIPPI_IDS is set there)
    match s {
        Some(s) => {
            let mut v = format!("{}:{}:{}", s.nucleus_mod, s.nucleus_file, s.hex());
            if let Some(p) = s.partner {
                v += &format!(":{}:{}", p.nucleus_file, skins_host::hex32(&p.sha256));
            }
            unsafe { std::env::set_var(OWN_SKIN_ENV, v) };
        }
        None => unsafe { std::env::remove_var(OWN_SKIN_ENV) },
    }
}

pub fn own_from_env() -> Option<SkinSource> {
    let v = std::env::var(OWN_SKIN_ENV).ok()?;
    let f: Vec<&str> = v.split(':').collect();
    let partner = match f.len() {
        3 => None,
        5 => Some(PartnerSource { nucleus_file: f[3].parse().ok()?, sha256: SkinSource::parse_hex(f[4])? }),
        _ => return None,
    };
    Some(SkinSource { nucleus_mod: f[0].parse().ok()?, nucleus_file: f[1].parse().ok()?, sha256: SkinSource::parse_hex(f[2])?, partner })
}

/// At the lock-in: what the Slippi wire carries for costume `color` of external character `ck` (the skin's retail
/// `like` colour) and the skin this side shows in the match (sourced, its skeleton passed; [`our_message`] says what the
/// peer hears of it).
pub fn at_lock(ck: u8, color: u8) -> (u8, Option<SkinSource>) {
    let wire = skins_host::RetailColorCK(ck as i32, color as i32).clamp(0, 255) as u8;
    (wire, skins_host::OwnSourceCK(ck as i32, color as i32))
}

/// What a peer is told of our own skin: never a local one, but the pieces of a mix, FX, and Toy Box props.
fn our_message(port: u8, character: u8, colour: u8, own: Option<&SkinSource>) -> SkinsMsg {
    let skin = own.filter(|s| !s.is_local()).map(wire_of);
    SkinsMsg {
        version: melee_net::slippi::OUR_SKINS_VERSION,
        port,
        character,
        colour,
        skin,
        mix: own.map_or([0; 5], stage_looks::posts),
        fx: melee_engine::own_fx::saved_effects(character),
        props: melee_engine::props::saved_props_recipe(character),
    }
}

/// This side's 0xDF for port `local_port` (0-based): sent only to a peer whose hello set the skins bit. True if sent.
pub fn send_ours(cl: &mut melee_net::slippi::Client, local_port: u8, ck: u8, wire_colour: u8, own: Option<&SkinSource>) -> bool {
    let m = our_message(local_port, ck, wire_colour, own);
    let sent = cl.send_our_skins(&m);
    let shows = m.skin.map_or(if m.mix == [0; 5] { "retail" } else { "a mix" }.to_string(), |w| source_of(w).short());
    eprintln!("skins: our skin message {} ({shows})", if sent { "sent" } else { "not sent: the peer does not announce skins" });
    sent
}

/// Freeze FX and Toy Box props after selections, using the same port, fighter and color check as the skin exchange.
pub fn at_effects_launch(cl: &melee_net::slippi::Client, local: (u8, u8), remote: (u8, u8, u8), msg: Option<&SkinsMsg>) {
    let matched = msg.filter(|m| (m.port, m.character, m.colour) == remote);
    let peer_fx = matched.and_then(|m| m.fx.as_deref());
    let fx = std::array::from_fn(|i| {
        if i == local.0 as usize {
            cl.own_workshop()
        } else if i == remote.0 as usize {
            peer_fx
        } else {
            None
        }
    });
    melee_engine::own_fx::begin_match(fx, Some(local));

    let peer_props = matched.and_then(|m| m.props.as_deref());
    let prop_ports = std::array::from_fn(|i| {
        if i == local.0 as usize {
            cl.own_props().map(|r| (local.1, r, false))
        } else if i == remote.0 as usize {
            peer_props.map(|r| (remote.1, r, true))
        } else {
            None
        }
    });
    melee_engine::props::begin_match_recipes(prop_ports, Some(local));
}

/// At the match launch (before the scene starts): the per-port presentation override for the local player's own skin
/// and the peer's, from the peer's last skin message. `remote` is the peer's (port 0-based, external character, wire
/// colour) from its selections. Sets skins_host's override (keeping any ports already set) and closes the exchange.
/// The peer's mix comes later: [`stage_looks::waits_for_theirs`].
pub fn at_match_launch(cl: &mut melee_net::slippi::Client, local: (u8, u8), remote: (u8, u8, u8), own: Option<SkinSource>, mods: Option<&std::path::Path>) -> [Option<SkinSource>; 4] {
    let (local_port, _) = local;
    let mut ov: [Option<SkinSource>; 4] = std::array::from_fn(|i| skins_host::PortOverride(i as i32));
    if let (Some(s), true) = (own, (local_port as usize) < 4) {
        ov[local_port as usize] = Some(s);
    }
    let (rp, rch, _) = remote;
    let msg = cl.peer_skins();
    cl.close_skins();
    let why = |w: &str| eprintln!("skins: p{} stays retail: {w}", rp + 1);
    let fits = |m: &SkinsMsg| (m.port, m.character, m.colour) == remote;
    at_effects_launch(cl, local, remote, msg.as_ref());
    let mix = msg.as_ref().filter(|m| fits(m)).map_or([0; 5], |m| m.mix);
    let lacks = stage_looks::theirs(rp, rch, mix);
    if mix != [0; 5] && stage_looks::run_mods().is_none() {
        why("no mix is shown in a match with a process of its own");
    }
    if !lacks.is_empty() {
        why("outfits of its mix are not installed");
        fetch_in_background(lacks, mods);
    }
    if let Some(m) = msg {
        if !fits(&m) {
            why("the skin message does not match the peer's selections");
        } else if let Some(src) = m.skin.map(source_of) {
            // the registry when it is built (the select's process); before the engine boots (a match started straight
            // from the link), what the mods folder holds; the scene launch still checks the row (skins_host)
            let on_disk = if skins_host::built() { Vec::new() } else { mods.map(crate::skin_store::installed_sources).unwrap_or_default() };
            let installed = |s: &SkinSource| skins_host::installed_unit(s) || on_disk.iter().any(|d| d.sha256 == s.sha256 && d.partner == s.partner);
            let approved = approved_now(mods);
            match decide(&m, &installed, approved.as_ref()) {
                Decision::Show => {
                    if (rp as usize) < 4 {
                        ov[rp as usize] = Some(src);
                    }
                }
                Decision::FetchThenShow(src) => {
                    why(&format!("approved, not installed ({})", src.short()));
                    fetch_in_background(vec![src], mods);
                }
                Decision::Standard => why(&format!("not installed and not approved ({})", src.short())),
            }
        }
    }
    skins_host::set_port_override(ov);
    ov
}

/// The fx-check fixture uses the real reliable transport with ephemeral loopback sockets.
pub fn check_workshop_link(p1: &str, p2: &str) -> Result<(), String> {
    use melee_net::slippi::{Client, Note, OurHello, Selections, Status, FEAT_SKINS, FEAT_WORKSHOP};
    use melee_net::transport::{Addr, Transport, UdpTransport};
    use std::time::{Duration, Instant};

    fn pump(a: &mut Client, b: &mut Client, mut done: impl FnMut(&mut Client, &mut Client) -> bool) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            a.poll();
            b.poll();
            if done(a, b) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err("Workshop loopback timed out".into())
    }

    const IP: u32 = 0x7F00_0001;
    let a = UdpTransport::open(IP, 0).map_err(|e| e.to_string())?;
    let b = UdpTransport::open(IP, 0).map_err(|e| e.to_string())?;
    let (pa, pb) = (a.local_port(), b.local_port());
    let mut a = Client::new(Box::new(a), 0, Addr::new(IP, pb), 1);
    let mut b = Client::new(Box::new(b), 1, Addr::new(IP, pa), 0);
    pump(&mut a, &mut b, |a, b| {
        [a, b].iter().all(|c| c.status == Status::Connected && c.peer_is_ours(FEAT_WORKSHOP))
    })?;
    let sel = Selections { character_id: 2, character_color: 0, is_character_selected: true, ..Default::default() };
    let make = |port, fx: &str| SkinsMsg {
        version: 1, port, character: 2, colour: 0, skin: None, mix: [0; 5], fx: Some(fx.to_owned()), props: None,
    };
    a.send_our_skins(&make(0, p1));
    a.set_match_selections(sel);
    b.send_our_skins(&make(1, p2));
    b.set_match_selections(sel);
    let mut picked = [false; 2];
    pump(&mut a, &mut b, |a, b| {
        for (client, saw) in [a, b].into_iter().zip(&mut picked) {
            while let Some(note) = client.next_note() {
                *saw |= matches!(note, Note::Selections(s) if s.is_character_selected);
            }
        }
        picked == [true; 2]
    })?;
    let received = |c: &Client, fx: &str| c.peer_skins().is_some_and(|m| m.fx.as_deref() == Some(fx));
    let tp = UdpTransport::open(IP, 0).map_err(|e| e.to_string())?;
    let imported = Client::import(Box::new(tp), &a.export()).ok_or("Workshop link handoff refused")?;
    if !received(&a, p2) || !received(&b, p1) || !received(&imported, p2) || imported.own_workshop() != Some(p1) {
        return Err("Workshop packets failed to arrive before selections or survive link handoff".into());
    }

    a.start_game();
    b.send_our_skins(&make(1, p1));
    b.set_match_selections(sel);
    pump(&mut a, &mut b, |a, _| a.has_next_selections())?;
    if !received(&a, p2) {
        return Err("next-game effects changed the running match".into());
    }
    a.end_game();
    if !received(&a, p1) {
        return Err("early next-game effects were lost".into());
    }

    b.end_game();
    b.send(&OurHello::encode(1, FEAT_SKINS));
    pump(&mut a, &mut b, |a, _| !a.peer_is_ours(FEAT_WORKSHOP))?;
    a.send_our_skins(&make(0, p1));
    pump(&mut a, &mut b, |_, b| b.peer_skins().is_some())?;
    if b.peer_skins().is_none_or(|m| m.version != 1 || m.fx.is_some()) || a.own_workshop() != Some(p1) {
        return Err("legacy peer did not receive a v1 skin packet with local FX retained".into());
    }
    println!("PASS Workshop loopback ordering, link handoff, rematch and legacy negotiation");
    Ok(())
}

/// A netplay session, or an online select: a match may start from it any moment.
pub fn online() -> bool {
    use melee_modes::tu::slippi_css as css;
    css::rollback_is_live() || css::active() || css::on_sss()
}

/// Wait until no rollback game is alive (nucleus/mod.rs: no network starts during a netplay session). False when the
/// wait ran out (`limit`).
pub(crate) fn wait_out_netplay(limit: std::time::Duration) -> bool {
    let t = std::time::Instant::now();
    while melee_modes::tu::slippi_css::rollback_is_live() {
        if t.elapsed() > limit {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    true
}

/// The skin is in the mods folder, on or off, or the player removed it.
fn was_here(mods: &std::path::Path, src: &SkinSource) -> bool {
    let id = crate::skin_store::mod_id(src);
    mods.join(&id).is_dir() || subdirs(&mods.join(".removed")).iter().any(|d| d.starts_with(&id))
}

/// A worker thread fetches and stages approved skins (skin_store) once the match is over: never the game thread,
/// never during a netplay session (it waits each match out, up to an hour, then gives up; a download stops when one
/// starts). What the player turned off or removed stays that way.
fn fetch_in_background(skins: Vec<SkinSource>, mods: Option<&std::path::Path>) {
    let mods = mods.map(std::path::Path::to_path_buf).or_else(crate::skin_store::player_mods_dir);
    let _ = std::thread::Builder::new().name("skin fetch".into()).spawn(move || {
        let _s = melee_engine::arena::SysScope::enter();
        let st = Store { stop: melee_modes::tu::slippi_css::rollback_is_live, ..Store::from_env(mods) };
        for src in skins {
            while !st.mods.as_deref().is_some_and(|m| was_here(m, &src)) {
                // the match starts right after the launch: let the rollback game come up, then wait it out
                std::thread::sleep(std::time::Duration::from_secs(2));
                if !wait_out_netplay(std::time::Duration::from_secs(3600)) {
                    return;
                }
                match st.install(&src) {
                    Ok(_) => eprintln!("skins: {} fetched: shown from the next match", src.short()),
                    Err(_) if (st.stop)() => continue, // the next match: after it
                    Err(e) => eprintln!("skins: {} not fetched: {e}", src.short()),
                }
                break;
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Held by a test that puts a registry in the process.
    pub(crate) static REGISTRY: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn src(n: u8, partner: bool) -> SkinSource {
        SkinSource { nucleus_mod: 12816, nucleus_file: 7000 + n as i64, sha256: [n; 32], partner: partner.then_some(PartnerSource { nucleus_file: 8000, sha256: [n ^ 0xFF; 32] }) }
    }
    fn msg(s: Option<SkinSource>) -> SkinsMsg {
        SkinsMsg { version: 1, port: 1, character: 14, colour: 2, skin: s.as_ref().map(wire_of), mix: [0; 5], fx: None, props: None }
    }
    fn list(entries: &[SkinSource]) -> ApprovedList {
        ApprovedList { list_version: 7, skins: entries.iter().map(|s| ApprovedEntry { source: *s, character: 14, colour: 2, title: String::new(), author: String::new(), page_url: String::new(), seed: false }).collect() }
    }

    #[test]
    fn blocked_skins_are_never_shown_or_fetched() {
        let bad = SkinSource { nucleus_mod: 17331, nucleus_file: 15904, sha256: SkinSource::parse_hex(BLOCKED[0].0).unwrap(), partner: None };
        assert!(blocked(&bad).is_some());
        assert!(blocked(&src(1, false)).is_none());
        // installed and approved: still retail
        assert_eq!(decide(&msg(Some(bad)), &|_| true, &list(&[bad])), Decision::Standard);
        assert!(list(&[bad]).approves(&bad).is_none());
        // the table is data: any hash in it, either case
        let up: &'static str = Box::leak(src(3, false).hex().to_uppercase().into_boxed_str());
        assert_eq!(blocked_in(&[(up, "why")], &src(3, false)), Some("why"));
        assert_eq!(blocked_mod_ids()[..2], ["skins-nucleus-37f5d409832a5578", "skins-local-37f5d409832a5578"]);
        // every row is a full SHA-256
        for b in BLOCKED {
            assert!(SkinSource::parse_hex(b.0).is_some(), "{}", b.0);
        }
    }

    #[test]
    fn decide_installed_unapproved_shows() {
        let s = src(1, true);
        assert_eq!(decide(&msg(Some(s)), &|x| *x == s, &NoneApproved), Decision::Show);
        // one from our own mods: shown by who has the mod, and by nobody else
        let ours = SkinSource { nucleus_mod: skins_host::OURS, nucleus_file: 1, partner: None, ..s };
        assert_eq!(source_of(wire_of(&ours)), ours);
        assert_eq!([true, false].map(|has| decide(&msg(Some(ours)), &|x| has && *x == ours, &NoneApproved)), [Decision::Show, Decision::Standard]);
    }

    #[test]
    fn decide_approved_not_installed_fetches() {
        let s = src(2, true);
        // from the list's post, whatever the message says
        for told in [s, SkinSource { nucleus_mod: 1, ..s }] {
            assert_eq!(decide(&msg(Some(told)), &|_| false, &list(&[s])), Decision::FetchThenShow(s));
        }
        // approved with another partner file: not this skin
        let mut other = s;
        other.partner = Some(PartnerSource { nucleus_file: 8001, sha256: [9; 32] });
        assert_eq!(decide(&msg(Some(other)), &|_| false, &list(&[s])), Decision::Standard);
        // our own outfits need no list, with a partner that is ours too
        let own = wardrobe::source(TABLE.outfits[0].line, TABLE.outfits[0].fighter).unwrap();
        assert_eq!(decide(&msg(Some(SkinSource { nucleus_mod: 1, ..own })), &|_| false, &NoneApproved), Decision::FetchThenShow(own));
        assert_eq!(decide(&msg(Some(SkinSource { partner: s.partner, ..own })), &|_| false, &NoneApproved), Decision::Standard);
    }

    #[test]
    fn what_the_player_took_off_stays_off() {
        let t = crate::nucleus::installed::tests::Tmp::new("exchange");
        let id = |n: u8| crate::skin_store::mod_id(&src(n, false));
        t.put(&format!("{}/mod.json", id(1)), "{}");
        t.put(&format!(".removed/{}-1766880000/mod.json", id(2)), "{}");
        assert_eq!([1, 2, 3].map(|n| was_here(&t.0, &src(n, false))), [true, true, false]);
    }

    #[test]
    fn decide_unapproved_not_installed_standard() {
        assert_eq!(decide(&msg(Some(src(3, false))), &|_| false, &list(&[src(4, false)])), Decision::Standard);
        assert_eq!(decide(&msg(None), &|_| true, &list(&[])), Decision::Standard);
    }

    #[test]
    fn a_local_skin_is_mine_alone() {
        let mine = SkinSource::local([7; 32], None);
        assert_eq!(our_message(0, 2, 1, Some(&mine)), our_message(0, 2, 1, None));
        assert_eq!(our_message(0, 2, 1, Some(&src(1, false))).skin, Some(wire_of(&src(1, false))));
        // a peer that sends one anyway, even one installed here, and one with half an identity
        let half = SkinSource { nucleus_file: 0, ..src(1, false) };
        for s in [mine, half] {
            assert_eq!(decide(&msg(Some(s)), &|_| true, &list(&[s])), Decision::Standard);
        }
    }

    #[test]
    fn wire_roundtrip_and_env_handoff() {
        for s in [src(5, false), src(6, true)] {
            assert_eq!(source_of(wire_of(&s)), s);
            own_to_env(Some(&s));
            assert_eq!(own_from_env(), Some(s));
        }
        own_to_env(None);
        assert_eq!(own_from_env(), None);
    }

    /// The A7 §4 example, partner pair null; then one with a partner; malformed lists refused.
    #[test]
    fn approved_list_parses_the_contract_shape() {
        let h = "ab".repeat(32);
        let doc = format!(
            r#"{{"v":1,"list_version":7,"skins":[{{"nucleus_mod":12816,"nucleus_file":7271,"sha256":"{h}","partner_file":null,"partner_sha256":null,"character":12,"colour":0,"title":"Jessie","author":"SSBM Textures","page_url":"https://ssbmnucleus.net/post/12816/x","seed":true}},{{"nucleus_mod":5,"nucleus_file":6,"sha256":"{h}","partner_file":7,"partner_sha256":"{h}","character":14,"colour":2,"title":"t","author":"a","page_url":"u","seed":false}}]}}"#
        );
        let l = ApprovedList::parse(&doc).unwrap();
        assert_eq!((l.list_version, l.skins.len(), l.skins[0].seed, l.skins[0].character, l.skins[1].source.partner.map(|p| p.nucleus_file)), (7, 2, true, 12, Some(7)));
        assert_eq!(l.skins[0].title, "Jessie");
        assert_eq!([l.skins[1].source, src(1, false)].map(|s| l.approves(&s)), [Some(l.skins[1].source), None]);
        for bad in [doc.replace("\"v\":1", "\"v\":2"), doc.replace("\"partner_file\":null", "\"partner_file\":3"), doc.replacen(&h, "zz", 1), r#"{"v":1,"skins":[]}"#.to_string()] {
            assert!(ApprovedList::parse(&bad).is_err(), "{bad}");
        }
    }

    /// The real GET against a loopback mock (the site does not serve it yet).
    #[test]
    fn approved_list_get_through_a_loopback_mock() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = "cd".repeat(32);
        let body = format!(r#"{{"v":1,"list_version":3,"skins":[{{"nucleus_mod":1,"nucleus_file":2,"sha256":"{h}","partner_file":null,"partner_sha256":null,"character":2,"colour":0,"title":"","author":"","page_url":"","seed":true}}]}}"#);
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut b = [0u8; 2048];
            let n = c.read(&mut b).unwrap();
            let req = String::from_utf8_lossy(&b[..n]).to_string();
            let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            req
        });
        let got = fetch_approved(&crate::ladder_api::Base::loopback(port)).unwrap();
        assert_eq!((got.list_version, got.skins.len(), got.skins[0].seed), (3, 1, true));
        let req = t.join().unwrap();
        assert!(req.starts_with("GET /ladder/api/skins/approved "), "{req}");
        assert!(!req.contains("Authorization"), "a public GET carries no token");
    }

    #[test]
    fn wire_colour_is_like_colour() {
        let _one = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        // no registry: a colour passes through, and no skin is announced
        assert_eq!(at_lock(2, 3), (3, None));
        // my own converted skin: its retail colour on the wire, itself on my screen
        let mine = SkinSource::local([7; 32], None);
        let mut r = skins_host::Reg::default();
        r.add(&skins_host::Costume { fk: 1, like: 2, source: Some(mine), shareable: true, ..Default::default() });
        r.finalize(&|_| 4, &|_| None);
        skins_host::install_for_test(Some(r));
        let got = at_lock(2, 4);
        skins_host::install_for_test(None);
        assert_eq!(got, (2, Some(mine)));
    }

    #[test]
    fn props_exchange_loopback_handoff_and_online_clamping() {
        use melee_engine::props::model::{PropInstance, SocketId, ONLINE_MAX_POS, ONLINE_MAX_SCALE};
        use melee_engine::props::{clear_match, recorded_props_recipe, save, set_opponent_props_visible};
        use melee_net::slippi::{Client, Note, Selections, Status, FEAT_PROPS};
        use melee_net::transport::{Addr, Transport, UdpTransport};
        use std::time::{Duration, Instant};

        fn pump(a: &mut Client, b: &mut Client, mut done: impl FnMut(&mut Client, &mut Client) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                a.poll();
                b.poll();
                if done(a, b) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("props loopback timed out");
        }

        const IP: u32 = 0x7F00_0001;
        let ta = UdpTransport::open(IP, 0).unwrap();
        let tb = UdpTransport::open(IP, 0).unwrap();
        let (pa, pb) = (ta.local_port(), tb.local_port());
        let mut a = Client::new(Box::new(ta), 0, Addr::new(IP, pb), 1);
        let mut b = Client::new(Box::new(tb), 1, Addr::new(IP, pa), 0);
        pump(&mut a, &mut b, |a, b| {
            [a, b].iter().all(|c| c.status == Status::Connected && c.peer_is_ours(FEAT_PROPS))
        });

        // P1 wears Falco crown; P2 sends an oversized Kirby cone to verify online clamping on receive.
        let p1_recipe = save::encode_recipe(&[PropInstance::new(1, "crown", SocketId::Head)]);
        let mut p2_giant = PropInstance::new(1, "traffic_cone", SocketId::Head);
        p2_giant.position = [18.0, 0.0, 0.0];
        p2_giant.scale = [4.0, 4.0, 4.0];
        let p2_recipe = save::encode_recipe(&[p2_giant]);

        let sel_p1 = Selections { character_id: 20, character_color: 0, is_character_selected: true, ..Default::default() };
        let sel_p2 = Selections { character_id: 6, character_color: 0, is_character_selected: true, ..Default::default() };
        a.send_our_skins(&SkinsMsg { version: 3, port: 0, character: 20, colour: 0, skin: None, mix: [0; 5], fx: None, props: Some(p1_recipe.clone()) });
        a.set_match_selections(sel_p1);
        b.send_our_skins(&SkinsMsg { version: 3, port: 1, character: 6, colour: 0, skin: None, mix: [0; 5], fx: None, props: Some(p2_recipe.clone()) });
        b.set_match_selections(sel_p2);

        let mut picked = [false; 2];
        pump(&mut a, &mut b, |a, b| {
            for (client, saw) in [a, b].into_iter().zip(&mut picked) {
                while let Some(note) = client.next_note() {
                    *saw |= matches!(note, Note::Selections(s) if s.is_character_selected);
                }
            }
            picked == [true; 2]
        });

        // Link handoff preserves own_props and peer_skins.props.
        let tp = UdpTransport::open(IP, 0).unwrap();
        let imported = Client::import(Box::new(tp), &a.export()).unwrap();
        assert_eq!(imported.own_props(), Some(p1_recipe.as_str()));
        let peer_msg = imported.peer_skins().unwrap();
        assert_eq!(peer_msg.props.as_deref(), Some(p2_recipe.as_str()));

        // Match launch freezes both ports and clamps remote P2 to competitive online bounds.
        set_opponent_props_visible(true);
        at_effects_launch(&imported, (0, 20), (1, 6, 0), Some(&peer_msg));
        let p1_frozen = recorded_props_recipe(0, 20).unwrap();
        let p2_frozen = recorded_props_recipe(1, 6).unwrap();
        assert_eq!(save::decode_recipe(&p1_frozen).unwrap()[0].prop, "crown");
        let p2_dec = save::decode_recipe(&p2_frozen).unwrap();
        assert!((p2_dec[0].position[0] - ONLINE_MAX_POS).abs() < 1e-3);
        assert!((p2_dec[0].scale[0] - ONLINE_MAX_SCALE).abs() < 1e-3);

        // Next-game prop change sent mid-match must not alter the running match's peer_skins.
        a.start_game();
        b.send_our_skins(&SkinsMsg { version: 3, port: 1, character: 6, colour: 0, skin: None, mix: [0; 5], fx: None, props: Some(p1_recipe.clone()) });
        b.set_match_selections(sel_p2);
        pump(&mut a, &mut b, |a, _| a.has_next_selections());
        assert_eq!(a.peer_skins().and_then(|m| m.props), Some(p2_recipe));
        clear_match();
    }
}
