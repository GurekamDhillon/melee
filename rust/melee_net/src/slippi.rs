//! Slippi Dolphin's online netplay messages and the peer-to-peer client that carries them over ENet
//! (docs/rust-port/notes/slippi-online.md section 1). Our own implementation of the protocol as Slippi Dolphin
//! `0653df819` speaks it (`SlippiNetplay.cpp`): `sf::Packet` encoding (big-endian integers, bool = 1 byte, string =
//! u32 length + bytes), three ENet channels (0 reliable for everything but the pads, 1 unsequenced for pads, acks
//! and suggestions, 2 unsequenced for the acks sent while handling a pad), a resend-until-acked local pad queue of
//! up to 128 frames (sent again on stalled frames, `resend_pads`), acks only for pads that added frames, ping from
//! ack round trips and Slippi's time offset.
//!
//! Direct connections only: both sides know the other's address and connect to it at once (as Slippi does after
//! matchmaking). Nothing here talks to a matchmaking server, STUN or any Slippi service.

use crate::enet::{Event, Host, PeerState};
use crate::transport::{Addr, Transport};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

pub const MSG_PAD: u8 = 0x80;
pub const MSG_PAD_ACK: u8 = 0x81;
pub const MSG_MATCH_SELECTIONS: u8 = 0x82;
pub const MSG_CONN_SELECTED: u8 = 0x83;
pub const MSG_CHAT_MESSAGE: u8 = 0x84;
pub const MSG_COMPLETE_STEP: u8 = 0x85;
pub const MSG_SYNCED_STATE: u8 = 0x86;
pub const MSG_PAD_SUGGESTION: u8 = 0x87;
pub const MSG_PLAYER_DROP: u8 = 0x88;
/// Hero's Melee Unlocked build announcement (`NP_MSG_MU_BUILD`). We answer a Melee Unlocked peer's own with
/// [`mu_build_reply`] (early inputs, chat); it never claims pre-match pings (caps bit 1), so we never owe the ping a
/// peer with that bit expects.
pub const MSG_MU_BUILD: u8 = 0xE0;
/// Hero's Melee Unlocked early pad (`NP_MSG_MU_EARLY_PAD`): 'M' 'U' 'E', version 1, the sender's player port, the
/// target pad frame (i32, big-endian, Slippi's online frame numbers), the eight pad bytes. Unsequenced on channel 1.
/// Sent only to a peer whose build message (0xE0) set capability bit 0 ([`MU_CAP_EARLY_INPUTS`]) or whose
/// [`OurHello`] set [`FEAT_EARLY_INPUTS`]; a stock Slippi Dolphin peer never gets one. Wire form and gating as in
/// Melee Unlocked 1.0.64 (`port/runtime/hle/slippi_net.cpp`, Hero, GPL-2.0-or-later, used here under GPL-3.0+),
/// itself based on Arte's subframe rollback (see `early.rs`).
pub const MSG_MU_EARLY_PAD: u8 = 0xE1;
/// Capability bit 0 of the build message's first capability byte: the sender takes early pads (0xE1).
pub const MU_CAP_EARLY_INPUTS: u8 = 0x01;
/// The early pad message's length: id, 'MUE', version, port, target, pad.
pub const MU_EARLY_PAD_LEN: usize = 1 + 3 + 1 + 1 + 4 + 8;
/// Melee Unlocked's chat line (`NP_MSG_MU_CHAT`, [`crate::chat_wire`]): reliable on channel 0, sent only to a peer whose
/// build message carried [`CAPS4_CHAT`], and taken only from one. Never part of the game.
pub const MSG_MU_CHAT: u8 = 0xEC;
/// `MU_BUILD_CAPS4_CHAT`: the fourth capability byte's chat bit (Melee Unlocked 1.0.64 `slippi_net.h`).
pub const CAPS4_CHAT: u8 = 0x40;
/// `MU_BUILD_CAPS2_FRIENDS_LOBBY`. The second capability byte must be non-zero for a Melee Unlocked reader to go on to
/// the third and fourth bytes (`has_caps3 = caps2 && ...`); this bit's claim (playing a YouGame Friends lobby's frozen
/// setup) only matters inside a YouGame Friends lobby, which our build never joins, so it is the one that claims nothing
/// on a Slippi connection.
pub const CAPS2_FRIENDS_LOBBY: u8 = 0x01;
/// A chat message's size limits on the wire, id byte included (Melee Unlocked's receive check).
pub const MU_CHAT_MIN: usize = 12;
pub const MU_CHAT_MAX: usize = 1024;
/// Our own build's hello (this engine, not Hero's): sent once when the link comes up, so two of our builds know each
/// other (see [`OurHello`]). 0xDE is free in every id table a Slippi-wire peer may use: stock Slippi Dolphin
/// (Ishiiruka and mainline `NetPlayProto.h`: 0x10-0x71 Dolphin netplay, 0x80-0x88 Slippi incl. the Ranked game-prep
/// 0x85 / synced state 0x86, golf 0x90-0x94, 0xA0-0xA7, 0xB0-0xB1, 0xC0-0xC4, 0xD0-0xD1, 0xE0-0xE2, 0xF0-0xF2) and
/// Hero's Melee Unlocked (0xE0 build, 0xE1 early pad, 0xE2 ping). Stock `OnData` sends any other id to `default:
/// WARN_LOG("Unknown message received")` and goes on; so do Melee Unlocked (`default: log`) and our `on_data`.
pub const MSG_OUR_HELLO: u8 = 0xDE;
/// Our build's skin message ([`SkinsMsg`], skins everywhere Task 9): which Nucleus skin this side's player shows. Sent
/// only to a peer whose [`OurHello`] set [`FEAT_SKINS`], reliable on channel 0, at the lock-in and again on a change,
/// before the match launches. 0xDF is free in the same tables as 0xDE (stock Slippi Dolphin, Melee Unlocked's
/// 0xE0-0xE2 / 0xEC / 0xED); a peer that does not know it drops it as an unknown id. Never part of the game.
pub const MSG_OUR_SKINS: u8 = 0xDF;
/// The stages' forms ([`FormsMsg`]), our own build's: sent only to a peer whose hello set [`FEAT_FORMS`], once the link
/// is up and again right before the selections, on the same reliable channel.
pub const MSG_OUR_FORMS: u8 = 0xDD;
/// The tag after the id.
pub const OUR_SKINS_TAG: &[u8; 4] = b"GDMS";
pub const OUR_SKINS_VERSION: u8 = 1;

/// `SLIPPI_PAD_WIRE_SIZE`: the game's 8 pad bytes plus the owner's random byte.
pub const PAD_WIRE: usize = 9;
/// Pad packet header: id, s32 frame, u8 port, s32 checksum frame, u32 checksum.
pub const PAD_HEADER: usize = 14;
/// Most pads one packet may add (`OnData` rejects more).
pub const MAX_PADS_PER_PACKET: i64 = 128;
/// `SLIPPI_ONLINE_LOCKSTEP_INTERVAL`: offset samples kept per peer.
pub const OFFSET_SAMPLES: usize = 30;
/// One frame at 59.94 Hz in microseconds, as Slippi counts it.
pub const FRAME_US: i64 = 16683;

/// `sf::Packet` writer.
#[derive(Default, Clone, Debug)]
pub struct PacketW(pub Vec<u8>);
impl PacketW {
    pub fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    pub fn bool(self, v: bool) -> Self {
        self.u8(v as u8)
    }
    pub fn u16(mut self, v: u16) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn i32(self, v: i32) -> Self {
        self.u32(v as u32)
    }
    pub fn bytes(mut self, b: &[u8]) -> Self {
        self.0.extend_from_slice(b);
        self
    }
    pub fn string(self, s: &str) -> Self {
        self.u32(s.len() as u32).bytes(s.as_bytes())
    }
}

/// `sf::Packet` reader: every read fails (None) past the end, as `packet >> x` does.
pub struct PacketR<'a> {
    pub b: &'a [u8],
    pub o: usize,
}
impl<'a> PacketR<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        PacketR { b, o: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.o..self.o + n)?;
        self.o += n;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    pub fn bool(&mut self) -> Option<bool> {
        self.u8().map(|v| v != 0)
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_be_bytes([s[0], s[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }
    pub fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        self.take(n).map(|s| String::from_utf8_lossy(s).into_owned())
    }
}

/// `SlippiPlayerSelections` as MATCH_SELECTIONS carries it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selections {
    pub character_id: u8,
    pub character_color: u8,
    pub is_character_selected: bool,
    pub player_idx: u8,
    pub stage_id: u16,
    pub is_stage_selected: bool,
    pub rng_offset: u32,
    pub team_id: u8,
    pub alt_stage_mode: u8,
}

impl Selections {
    pub fn encode(&self) -> Vec<u8> {
        PacketW::default()
            .u8(MSG_MATCH_SELECTIONS)
            .u8(self.character_id)
            .u8(self.character_color)
            .bool(self.is_character_selected)
            .u8(self.player_idx)
            .u16(self.stage_id)
            .bool(self.is_stage_selected)
            .u32(self.rng_offset)
            .u8(self.team_id)
            .u8(self.alt_stage_mode)
            .0
    }
    /// The body after the id byte.
    pub fn decode(r: &mut PacketR) -> Option<Selections> {
        Some(Selections {
            character_id: r.u8()?,
            character_color: r.u8()?,
            is_character_selected: r.bool()?,
            player_idx: r.u8()?,
            stage_id: r.u16()?,
            is_stage_selected: r.bool()?,
            rng_offset: r.u32()?,
            team_id: r.u8()?,
            alt_stage_mode: r.u8()?,
        })
    }
}

/// A SLIPPI_PAD packet: `pads[0]` is `frame`, `pads[i]` is `frame - i`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadMsg {
    pub frame: i32,
    pub port: u8,
    pub checksum_frame: i32,
    pub checksum: u32,
    pub pads: Vec<[u8; PAD_WIRE]>,
}

impl PadMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketW::default().u8(MSG_PAD).i32(self.frame).u8(self.port).i32(self.checksum_frame).u32(self.checksum);
        for p in &self.pads {
            w = w.bytes(p);
        }
        w.0
    }
    pub fn decode(b: &[u8]) -> Option<PadMsg> {
        let mut r = PacketR::new(b);
        if r.u8()? != MSG_PAD {
            return None;
        }
        let frame = r.i32()?;
        let port = r.u8()?;
        let checksum_frame = r.i32()?;
        let checksum = r.u32()?;
        let pads = b[PAD_HEADER..].chunks_exact(PAD_WIRE).map(|c| c.try_into().unwrap()).collect();
        Some(PadMsg { frame, port, checksum_frame, checksum, pads })
    }
}

/// `SLIPPI_SYNCED_STATE` (0x86): `u8 player port, string match_id, u32 game_idx, u32 tiebreak_idx, u32 seconds_remaining,
/// 4 x (u8 stocks, u16 current_health)`: what a client sends after a game that ended on a desync (ranked), so both
/// restart the game from the same state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncedMsg {
    pub port: u8,
    pub match_id: String,
    pub game_idx: u32,
    pub tiebreak_idx: u32,
    pub state: melee_core::slippi_online::SyncedState,
}

impl SyncedMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketW::default().u8(MSG_SYNCED_STATE).u8(self.port).string(&self.match_id).u32(self.game_idx).u32(self.tiebreak_idx).u32(self.state.seconds);
        for f in &self.state.fighters {
            w = w.u8(f.stocks).u16(f.percent);
        }
        w.0
    }
    pub fn decode(b: &[u8]) -> Option<SyncedMsg> {
        let mut r = PacketR::new(b);
        if r.u8()? != MSG_SYNCED_STATE {
            return None;
        }
        let (port, match_id, game_idx, tiebreak_idx, seconds) = (r.u8()?, r.string()?, r.u32()?, r.u32()?, r.u32()?);
        let mut state = melee_core::slippi_online::SyncedState { seconds, ..Default::default() };
        for f in &mut state.fighters {
            *f = melee_core::slippi_online::SyncedFighter { stocks: r.u8()?, percent: r.u16()? };
        }
        // the peer's numbers start the recovery game: kept to the online match's limits
        Some(SyncedMsg { port, match_id, game_idx, tiebreak_idx, state: state.clamped() })
    }
}

pub fn encode_ack(frame: i32, port: u8) -> Vec<u8> {
    PacketW::default().u8(MSG_PAD_ACK).i32(frame).u8(port).0
}

/// `Note::Disconnected` reason when the peer address started a new match during ours (its process restarted).
/// The first bytes of a link `Client::export` wrote.
pub const LINK_MAGIC: &[u8] = b"SLNK1";

pub const REASON_PEER_RESTARTED: u32 = 0xFFFF_FFF0;
/// `Note::Disconnected` reason (and the word sent) when the peer's selections are outside the online set.
pub const REASON_BAD_SELECTIONS: u32 = 0xFFFF_FFF1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Initiated,
    Connected,
    Failed,
    Disconnected,
}

/// What the client tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Connected,
    Selections(Selections),
    /// A remote pad for (online frame); each frame once, in order.
    Pad { port: u8, frame: i32, pad: [u8; PAD_WIRE] },
    /// The peer's latest finalized checksum.
    Checksum { port: u8, frame: i32, value: u32 },
    Chat { port: u8, id: i32 },
    Disconnected { reason: u32 },
}

/// What a peer's `NP_MSG_MU_BUILD` (0xE0) said, parsed tolerantly: every field after the 'MUB' tag may be missing.
/// Layout: 'M' 'U' 'B', version (1), player port, mod_view, fingerprint len + bytes, name len + bytes, then optionally
/// capabilities (bit 0 early inputs, 1 answers pre-match pings, 2 Static engine, 3 ranked rules digest follows),
/// shield colour (1 + RGB, or 0), 64-byte rules digest (only with bit 3; not read here).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerBuild {
    pub version: u8,
    pub port: Option<u8>,
    /// the peer runs a mod (`mod_view`); false: the retail game
    pub mod_view: bool,
    pub fingerprint: String,
    pub name: String,
    /// None: the byte was absent (a build before capabilities)
    pub caps: Option<u8>,
    pub shield: Option<u32>,
    /// The later capability bytes, each None when the message stopped before it (Melee Unlocked's reader: the third
    /// byte is only read after a non-zero second one; the port colours sit between the third and the fourth).
    pub caps2: Option<u8>,
    pub caps3: Option<u8>,
    pub colours: Option<[u8; 2]>,
    pub caps4: Option<u8>,
    pub caps5: Option<u8>,
    /// the message ended before a field the layout always has
    pub truncated: bool,
    /// the packet as received (carried over a link hand-off)
    pub raw: Vec<u8>,
}

fn printable(b: &[u8]) -> String {
    b.iter().map(|&c| if (0x20..0x7f).contains(&c) { c as char } else { '?' }).collect()
}

impl PeerBuild {
    /// `b` is the whole packet including the 0xE0 id byte. None when it is not a build message (no 'MUB' tag).
    pub fn parse(b: &[u8]) -> Option<PeerBuild> {
        let mut r = PacketR::new(b);
        if r.u8()? != MSG_MU_BUILD || r.u8()? != b'M' || r.u8()? != b'U' || r.u8()? != b'B' {
            return None;
        }
        let mut o = PeerBuild { raw: b.to_vec(), ..Default::default() };
        let Some(v) = r.u8() else {
            o.truncated = true;
            return Some(o);
        };
        o.version = v;
        if v != 1 {
            return Some(o); // an unknown layout: noted, not read
        }
        macro_rules! need {
            ($e:expr) => {
                match $e {
                    Some(x) => x,
                    None => {
                        o.truncated = true;
                        return Some(o);
                    }
                }
            };
        }
        o.port = Some(need!(r.u8()));
        o.mod_view = need!(r.u8()) != 0;
        let n = need!(r.u8()) as usize;
        o.fingerprint = printable(need!(r.take(n)));
        let n = need!(r.u8()) as usize;
        o.name = printable(need!(r.take(n)));
        // from here on absence is normal (older builds stop earlier), in Melee Unlocked's reading order
        o.caps = r.u8();
        if o.caps.is_some_and(|c| c & 8 != 0) {
            r.take(64); // the ranked rules digest
        }
        if r.u8() == Some(1) {
            if let (Some(a), Some(b), Some(c)) = (r.u8(), r.u8(), r.u8()) {
                o.shield = Some(((a as u32) << 16) | ((b as u32) << 8) | c as u32);
            }
        }
        o.caps2 = r.u8();
        if o.caps2.is_some_and(|c| c != 0) {
            o.caps3 = r.u8();
        }
        if o.caps3.is_some() {
            if let (Some(a), Some(b)) = (r.u8(), r.u8()) {
                o.colours = Some([a, b]);
                o.caps4 = r.u8();
                if o.caps4.is_some() {
                    o.caps5 = r.u8();
                }
            }
        }
        Some(o)
    }

    /// The peer shows and sends chat lines (caps4 [`CAPS4_CHAT`]): the only kind of peer a chat line is sent to.
    pub fn takes_chat(&self) -> bool {
        self.caps4.is_some_and(|c| c & CAPS4_CHAT != 0)
    }

    /// Hero's Static recomp engine (capability bit 2); else the native Source Port.
    pub fn static_engine(&self) -> bool {
        self.caps.is_some_and(|c| c & 4 != 0)
    }

    pub fn capability_names(&self) -> Vec<&'static str> {
        let c = self.caps.unwrap_or(0);
        let mut v = vec![];
        if c & 1 != 0 {
            v.push("early inputs");
        }
        if c & 2 != 0 {
            v.push("answers pre-match pings");
        }
        if c & 4 != 0 {
            v.push("static engine");
        }
        if c & 8 != 0 {
            v.push("ranked rules digest");
        }
        if self.takes_chat() {
            v.push("chat");
        }
        v
    }

    /// "Melee Unlocked build: Source Port; mod <name> <fingerprint prefix>; capabilities ..."
    pub fn describe(&self) -> String {
        if self.version != 1 {
            return format!("Melee Unlocked build: unknown message version {}{}", self.version, if self.truncated { " (truncated)" } else { "" });
        }
        let kind = if self.static_engine() { "Static Recomp" } else { "Source Port" };
        let game = if self.mod_view {
            let fp: String = self.fingerprint.chars().take(16).collect();
            format!("mod {} {}", self.name, fp).trim_end().to_string()
        } else {
            "retail".to_string()
        };
        let caps = self.capability_names();
        let caps = if self.caps.is_none() {
            "unknown (older build)".to_string()
        } else if caps.is_empty() {
            "none".to_string()
        } else {
            caps.join(", ")
        };
        format!("Melee Unlocked build: {kind}; {game}; capabilities {caps}{}", if self.truncated { " (message truncated)" } else { "" })
    }
}

/// Whether this process says it takes chat (caps4 [`CAPS4_CHAT`] in [`mu_build_reply`], [`FEAT_CHAT`] in our hello).
/// Always, bar the test switch `MELEE_TEST_CHAT_OFF=1` (builds without real-net only), which plays a build without
/// chat: no bit, so a peer sends it nothing and this side sends that peer nothing either way.
/// The game's word on chat ([`chat_offered`]): something draws it and the player's setting is not Off. Installed once
/// from the bin (melee/src/chat.rs); unset (library tests): on. Lock-free: it may be asked from inside the chat service.
pub static CHAT_HOOK: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();

pub fn chat_offered() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let test_on = *V.get_or_init(|| {
        #[cfg(feature = "real-net")]
        let off = false;
        #[cfg(not(feature = "real-net"))]
        let off = std::env::var("MELEE_TEST_CHAT_OFF").is_ok_and(|v| v == "1");
        if off {
            eprintln!("slippi: TEST: chat not offered (MELEE_TEST_CHAT_OFF)");
        }
        !off
    });
    test_on && CHAT_HOOK.get().is_none_or(|f| f())
}

/// The [`OurHello`] tag after the id byte ("GD Melee Hello").
pub const OUR_HELLO_TAG: &[u8; 4] = b"GDMH";
/// The hello layout this build sends.
pub const OUR_HELLO_VERSION: u8 = 1;
/// Feature bits (bracket flow), reserved and named; a peer sets a bit once its build implements that feature.
/// The set procedure's stage strikes on the stage select.
pub const FEAT_STRIKES: u32 = 1 << 0;
/// Blind fighter declaration before the strikes.
pub const FEAT_DECLARE: u32 = 1 << 1;
/// The non-chooser's read-only mirror of the chooser's stage-select hover.
pub const FEAT_HOVER_MIRROR: u32 = 1 << 2;
/// What this build implements: the bracket procedure's strikes and declarations (scratch/bracket-strikes-plan.md G10).
/// Not the hover mirror (G9, not built).
pub const OUR_FEATURES: u32 = FEAT_STRIKES | FEAT_DECLARE | FEAT_SKINS | FEAT_WORKSHOP | FEAT_PROPS | FEAT_FORMS;
/// The features this process announces: [`OUR_FEATURES`], or `MELEE_NP_TEST_FEATURES` (tests only: `0` makes our build
/// act as one without the bracket flow, the plan's fallback pair; a number or `0x` hex; builds without real-net only).
pub fn our_features() -> u32 {
    static V: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        #[cfg(feature = "real-net")]
        let v: Option<u32> = None;
        #[cfg(not(feature = "real-net"))]
        let v = std::env::var("MELEE_NP_TEST_FEATURES").ok().and_then(|v| {
            let v = v.trim();
            v.strip_prefix("0x").map_or_else(|| v.parse().ok(), |h| u32::from_str_radix(h, 16).ok())
        });
        if let Some(f) = v {
            eprintln!("slippi: TEST: our features are {f:#x} (MELEE_NP_TEST_FEATURES)");
        }
        v.unwrap_or(OUR_FEATURES)
    })
}
/// Early inputs (0xE1, as with Melee Unlocked): this side takes the peer's early pads. Set by the sender only while its
/// "Early inputs" setting is on (see [`early_inputs_setting`]); between two of our builds this bit stands for the
/// build message's capability bit 0, so neither of them sends a 0xE0 the other would read as Melee Unlocked's.
pub const FEAT_EARLY_INPUTS: u32 = 1 << 3;
/// Proximity voice chat (0xED, as with Melee Unlocked; crate::voice): this side plays and sends voice on this link (a
/// YouGame match with voice chat on). Between two of our builds this bit stands for the build message's caps4
/// [`crate::voice::CAPS4_VOICE`], as [`FEAT_EARLY_INPUTS`] does for capability bit 0. Merge point: the chat lane's
/// FEAT_CHAT is bit 4.
pub const FEAT_VOICE: u32 = 1 << 5;
/// Text chat (0xEC, as with Melee Unlocked): this side shows and sends chat lines. Between two of our builds this bit
/// stands for the build message's caps4 [`CAPS4_CHAT`], as [`FEAT_EARLY_INPUTS`] does for capability bit 0.
pub const FEAT_CHAT: u32 = 1 << 4;
/// The skin exchange ([`MSG_OUR_SKINS`]): this side sends and takes 0xDF.
pub const FEAT_SKINS: u32 = 1 << 6;
/// Workshop FX1 payloads extend skins version 2. Version 1 is sent to peers without this bit.
pub const FEAT_WORKSHOP: u32 = 1 << 7;
/// Toy Box Props (`PROP1;...`) extend skins version 3. Peers without this bit receive v1/v2 without props.
pub const FEAT_PROPS: u32 = 1 << 8;
/// The forms of stages ([`MSG_OUR_FORMS`]): this side sends and takes 0xDD.
pub const FEAT_FORMS: u32 = 1 << 9;
/// Five 8 KiB sources in FX1 hex, with versioning and palettes.
pub const MAX_WORKSHOP_BYTES: usize = 84 * 1024;
/// Up to 32 placed props serialized as a compact `PROP1;...` recipe (~2.5 KiB typical).
pub const MAX_PROPS_BYTES: usize = 8 * 1024;
const FEATURE_NAMES: [(u32, &str); 10] = [
    (FEAT_STRIKES, "strikes"),
    (FEAT_DECLARE, "declare"),
    (FEAT_HOVER_MIRROR, "hover mirror"),
    (FEAT_EARLY_INPUTS, "early inputs"),
    (FEAT_CHAT, "chat"),
    (FEAT_VOICE, "voice"),
    (FEAT_SKINS, "skins"),
    (FEAT_WORKSHOP, "workshop"),
    (FEAT_PROPS, "props"),
    (FEAT_FORMS, "forms"),
];

/// A skin's identity on the wire (amendment A1): Nucleus mod and file ids (u32), the SHA-256, and the partner pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkinWireId {
    pub nucleus_mod: u32,
    pub nucleus_file: u32,
    pub sha256: [u8; 32],
    /// (partner_file, partner_sha256)
    pub partner: Option<(u32, [u8; 32])>,
}

/// The 0xDF message: `0xDF 'G' 'D' 'M' 'S' u8 version u8 port u8 character u8 colour u8 has [u32 mod u32 file
/// [32] sha u8 has_partner [u32 partner_file [32] partner_sha]] [5 x u32 mix]` (big-endian; plan Task 9 with amendment
/// A1). `colour` is the retail colour the skin stands in for (what the Slippi wire carries). A reader of version >= 1
/// takes the part it knows and skips what follows. Version 2 always writes the mix, then the Workshop byte count
/// (u32) and its UTF-8 record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinsMsg {
    pub version: u8,
    pub port: u8,
    pub character: u8,
    pub colour: u8,
    pub skin: Option<SkinWireId>,
    /// Pieces of our own outfits: the Nucleus post in each slot of the wardrobe, 0 for the fighter's own. No mix: all 0.
    pub mix: [u32; 5],
    pub fx: Option<String>,
    /// Toy Box Props recipe (`PROP1;...`) for this fighter, carried behind v3 when both peers announce [`FEAT_PROPS`].
    pub props: Option<String>,
}

impl SkinsMsg {
    pub fn encode(&self) -> Vec<u8> {
        let fx = self.fx.as_deref().filter(|s| s.len() <= MAX_WORKSHOP_BYTES);
        let props = self.props.as_deref().filter(|s| !s.is_empty() && s.len() <= MAX_PROPS_BYTES);
        let version = if props.is_some() {
            3
        } else if fx.is_some() {
            2
        } else {
            self.version.max(1)
        };
        let mut w = PacketW::default().u8(MSG_OUR_SKINS).bytes(OUR_SKINS_TAG).u8(version).u8(self.port).u8(self.character).u8(self.colour);
        match &self.skin {
            None => w = w.u8(0),
            Some(s) => {
                w = w.u8(1).u32(s.nucleus_mod).u32(s.nucleus_file).bytes(&s.sha256);
                w = match s.partner {
                    None => w.u8(0),
                    Some((f, h)) => w.u8(1).u32(f).bytes(&h),
                };
            }
        }
        if props.is_some() || fx.is_some() || self.mix != [0; 5] {
            w = self.mix.into_iter().fold(w, PacketW::u32);
        }
        if let Some(props) = props {
            // Version 3: u32 fx_len (0 if no fx) + fx_bytes, then u32 props_len + props_bytes.
            if let Some(fx) = fx {
                w = w.u32(fx.len() as u32).bytes(fx.as_bytes());
            } else {
                w = w.u32(0);
            }
            w = w.u32(props.len() as u32).bytes(props.as_bytes());
        } else if let Some(fx) = fx {
            w = w.u32(fx.len() as u32).bytes(fx.as_bytes());
        }
        w.0
    }

    /// `b` is the whole packet, id included. None for anything malformed (another id or tag, version 0, short).
    pub fn decode(b: &[u8]) -> Option<SkinsMsg> {
        let mut r = PacketR::new(b);
        if r.u8()? != MSG_OUR_SKINS || r.take(4)? != OUR_SKINS_TAG {
            return None;
        }
        let version = r.u8().filter(|&v| v >= 1)?;
        let (port, character, colour) = (r.u8()?, r.u8()?, r.u8()?);
        let skin = match r.u8()? {
            0 => None,
            1 => {
                let (m, f) = (r.u32()?, r.u32()?);
                let sha: [u8; 32] = r.take(32)?.try_into().ok()?;
                let partner = match r.u8()? {
                    0 => None,
                    1 => {
                        let pf = r.u32()?;
                        Some((pf, r.take(32)?.try_into().ok()?))
                    }
                    _ => return None,
                };
                Some(SkinWireId { nucleus_mod: m, nucleus_file: f, sha256: sha, partner })
            }
            _ => return None,
        };
        let mix: Option<Vec<u32>> = (0..5).map(|_| r.u32()).collect();
        // Malformed FX or props leave the legacy skin/mix part usable, including for older readers.
        let (fx, props) = if version == 2 && mix.is_some() {
            let fx = r.u32().filter(|&n| (1..=MAX_WORKSHOP_BYTES).contains(&(n as usize)))
                .and_then(|n| (r.b.len() - r.o == n as usize).then(|| &r.b[r.o..]))
                .and_then(|b| std::str::from_utf8(b).ok())
                .map(str::to_owned);
            (fx, None)
        } else if version == 3 && mix.is_some() {
            let fx_opt = r.u32().filter(|&n| (n as usize) <= MAX_WORKSHOP_BYTES).and_then(|n| {
                if n == 0 {
                    Some(None)
                } else {
                    r.take(n as usize)
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .map(|s| Some(s.to_owned()))
                }
            });
            match fx_opt {
                Some(fx) => {
                    let props = r.u32().filter(|&n| (1..=MAX_PROPS_BYTES).contains(&(n as usize)))
                        .and_then(|n| (r.b.len() - r.o == n as usize).then(|| &r.b[r.o..]))
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .map(str::to_owned);
                    (fx, props)
                }
                None => (None, None),
            }
        } else {
            (None, None)
        };
        Some(SkinsMsg { version, port, character, colour, skin, mix: mix.and_then(|m| m.try_into().ok()).unwrap_or_default(), fx, props })
    }
}

/// The 0xDD message: `0xDD 'G' 'D' 'M' 'F' u8 version u8 port [8] pick u16 n n x [8]` (big-endian). A form of a stage is a
/// file that stands in for Battlefield or Final Destination; it is named by the first bytes of its hash. A reader skips
/// what follows the part it knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormsMsg {
    pub port: u8,
    /// The form that the stage in this side's selections stands for (all 0: none).
    pub pick: Option<[u8; 8]>,
    /// The forms this side has.
    pub have: Vec<[u8; 8]>,
}

impl FormsMsg {
    const MOST: usize = 2048;

    pub fn encode(&self) -> Vec<u8> {
        let have = &self.have[..self.have.len().min(Self::MOST)];
        let w = PacketW::default().u8(MSG_OUR_FORMS).bytes(b"GDMF").u8(1).u8(self.port).bytes(&self.pick.unwrap_or_default()).bytes(&(have.len() as u16).to_be_bytes());
        have.iter().fold(w, |w, id| w.bytes(id)).0
    }

    pub fn decode(b: &[u8]) -> Option<FormsMsg> {
        let mut r = PacketR::new(b);
        if r.u8()? != MSG_OUR_FORMS || r.take(4)? != b"GDMF" || r.u8()? < 1 {
            return None;
        }
        let port = r.u8()?;
        let pick: [u8; 8] = r.take(8)?.try_into().ok()?;
        let n = u16::from_be_bytes(r.take(2)?.try_into().ok()?) as usize;
        let have = r.take(8 * n).filter(|_| n <= Self::MOST)?.chunks_exact(8).map(|c| c.try_into().unwrap()).collect();
        Some(FormsMsg { port, pick: Some(pick).filter(|p| *p != [0; 8]), have })
    }
}

/// The player's "Early inputs" setting (with `MELEE_EARLY_INPUTS=0|1` over it), as the game crate reads it
/// (`np_early::enabled`). Installed once from `main`; unset (library tests): off. Read when a client is made: a
/// change applies from the next connection, as in Melee Unlocked.
pub static EARLY_INPUTS_HOOK: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();
pub fn early_inputs_setting() -> bool {
    EARLY_INPUTS_HOOK.get().is_some_and(|f| f())
}

/// The build message this side sends to a Melee Unlocked peer (its own 0xE0 announced): the layout's fixed part with
/// no mod (mod_view 0, empty fingerprint and name), capability byte [`MU_CAP_EARLY_INPUTS`] when `early` (no pre-match
/// pings, not the Static engine, no rules digest), no shield colour. Without chat or voice nothing follows: Melee
/// Unlocked reads the missing second capability byte as 0 (a build of the 0.9.x layout), so none of its later features
/// is claimed. With either: second byte [`CAPS2_FRIENDS_LOBBY`] (its reader goes on to the third and fourth bytes only
/// after a non-zero second one), third byte 0, no port colours, fourth byte [`CAPS4_CHAT`] and/or
/// [`crate::voice::CAPS4_VOICE`]; no fifth byte. One message carries both, as Melee Unlocked keeps only a peer's latest
/// build message.
pub fn mu_build_reply(local_port: u8, early: bool, chat: bool, voice: bool) -> Vec<u8> {
    let mut b = vec![MSG_MU_BUILD, b'M', b'U', b'B', 1, local_port, 0, 0, 0, if early { MU_CAP_EARLY_INPUTS } else { 0 }, 0];
    if chat || voice {
        let caps4 = if chat { CAPS4_CHAT } else { 0 } | if voice { crate::voice::CAPS4_VOICE } else { 0 };
        b.extend_from_slice(&[CAPS2_FRIENDS_LOBBY, 0, 0, 0, caps4]);
    }
    b
}

/// One early pad as Melee Unlocked sends it (`NetplayClient::SendEarlyPad`).
pub fn encode_early_pad(port: u8, target: i32, pad: &[u8; 8]) -> Vec<u8> {
    PacketW::default().u8(MSG_MU_EARLY_PAD).bytes(b"MUE").u8(1).u8(port).i32(target).bytes(pad).0
}

/// (port, target, pad) of an early pad message; None for another id, tag, version, or a short one (Melee Unlocked
/// logs and drops those).
pub fn decode_early_pad(b: &[u8]) -> Option<(u8, i32, [u8; 8])> {
    let mut r = PacketR::new(b);
    if r.u8()? != MSG_MU_EARLY_PAD || r.take(3)? != b"MUE" || r.u8()? != 1 {
        return None;
    }
    let port = r.u8()?;
    let target = r.i32()?;
    let pad: [u8; 8] = r.take(8)?.try_into().ok()?;
    Some((port, target, pad))
}

/// The early pad send path for the sampler thread ([`Client::early_tx`]): the match's link, unsequenced on channel 1,
/// one datagram per pad, never through the client (which lives on the game thread).
pub struct EarlyTx {
    tx: crate::enet::UnseqSender,
    port: u8,
}

impl EarlyTx {
    /// `target`: the online frame the change first appears in; `pad`: the eight wire bytes.
    pub fn send(&self, target: i32, pad: &[u8; 8]) -> bool {
        self.tx.send(&encode_early_pad(self.port, target, pad))
    }
}

/// Our build's hello (`MSG_OUR_HELLO`, 0xDE), a session note only: it never touches pads, acks, selections, rollback
/// state or replays. Layout (big-endian, as `sf::Packet`): id 0xDE, tag 'G' 'D' 'M' 'H', u8 version, u8 sender's
/// player port, u32 feature bits. Version 1 is exactly that (11 bytes). A later version keeps this prefix and appends;
/// a reader takes the prefix of any version >= 1 and skips what follows, and keeps unknown feature bits as they came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OurHello {
    pub version: u8,
    pub port: u8,
    pub features: u32,
    /// the packet as received (carried over a link hand-off)
    pub raw: Vec<u8>,
}

impl OurHello {
    /// This build's hello from player `port`.
    pub fn encode(port: u8, features: u32) -> Vec<u8> {
        PacketW::default().u8(MSG_OUR_HELLO).bytes(OUR_HELLO_TAG).u8(OUR_HELLO_VERSION).u8(port).u32(features).0
    }

    /// `b` is the whole packet including the id byte. None when it is not one (another id, no tag, version 0, or
    /// shorter than the v1 prefix): such a packet is ignored like any unknown message.
    pub fn decode(b: &[u8]) -> Option<OurHello> {
        let mut r = PacketR::new(b);
        if r.u8()? != MSG_OUR_HELLO || r.take(4)? != OUR_HELLO_TAG {
            return None;
        }
        let version = r.u8().filter(|&v| v >= 1)?;
        let port = r.u8()?;
        let features = r.u32()?;
        Some(OurHello { version, port, features, raw: b.to_vec() })
    }

    pub fn has(&self, feature: u32) -> bool {
        self.features & feature == feature
    }

    /// The set bits by name; a bit this build does not know is "bit N".
    pub fn feature_names(&self) -> Vec<String> {
        (0..32)
            .map(|i| 1u32 << i)
            .filter(|b| self.features & b != 0)
            .map(|b| FEATURE_NAMES.iter().find(|(f, _)| *f == b).map_or_else(|| format!("bit {}", b.trailing_zeros()), |(_, n)| n.to_string()))
            .collect()
    }

    /// "protocol v1, features none" / "protocol v2, features strikes, bit 9"
    pub fn describe(&self) -> String {
        let f = self.feature_names();
        format!("protocol v{}, features {}", self.version, if f.is_empty() { "none".to_string() } else { f.join(", ") })
    }
}

/// Called from the netplay thread when a peer's build message is first seen or changes: the remote player's port and
/// what it said.
pub static BUILD_HOOK: std::sync::OnceLock<fn(u8, &PeerBuild)> = std::sync::OnceLock::new();

#[derive(Clone, Copy)]
struct Timing {
    frame: i32,
    time_us: i64,
}

/// One remote player's link and pad state (1v1: there is one).
struct Remote {
    addr: Addr,
    /// Hero's public fallback (slippi_address.h): the public address tried 2 s into a LAN attempt.
    fallback: Option<Addr>,
    fallback_started: bool,
    port: u8,
    /// The ENet peer slots we hold to this address (two when both sides connected at once).
    links: Vec<usize>,
    active: Option<usize>,
    head_frame: i32,
    last_acked: i32,
    ack_timers: VecDeque<Timing>,
    ping_us: i64,
    last_timing: Timing,
    offsets: Vec<i32>,
    offset_idx: usize,
    selections: Option<Selections>,
    build: Option<PeerBuild>,
    /// The peer's [`OurHello`], once one came (None: stock Slippi Dolphin, Melee Unlocked, or an older build of ours).
    hello: Option<OurHello>,
}

/// The netplay client (`SlippiNetplayClient`) for a direct 1v1: ENet host + Slippi messages.
pub struct Client {
    pub host: Host,
    pub local_port: u8,
    pub status: Status,
    remote: Remote,
    local_queue: VecDeque<(i32, [u8; PAD_WIRE], i32, u32)>,
    has_game_started: bool,
    /// Between `start_game` and the end of the match: the link set is fixed (see `on_disconnect`, `on_data`).
    in_game: bool,
    /// The opponent's next lock-in, sent on the match's own link before this side's match was over (Slippi Dolphin
    /// goes back to its select the frame its VS scene ends and locks in on Start; this side lingers for the last
    /// confirmed frames). Held until `end_game`, then taken like any lock-in on the select.
    next_selections: Option<Selections>,
    notes: VecDeque<Note>,
    t0: Instant,
    clock_us: Option<Box<dyn Fn() -> i64>>,
    started_at_us: i64,
    pub connect_timeout_ms: i64,
    /// Every remote (frame, checksum) seen, for the owner's frame-by-frame compare.
    pub remote_checksums: BTreeMap<i32, u32>,
    /// The peer's `SLIPPI_SYNCED_STATE` (desync recovery, ranked): the latest one received, and the one this side sent.
    pub remote_synced: Option<SyncedMsg>,
    pub local_synced: Option<SyncedMsg>,
    pub stats: ClientStats,
    /// Test hook (`MELEE_NP_TEST_SEND_BUILD`) already sent.
    test_build_sent: bool,
    /// Our [`OurHello`] went out on this link (once per session, when it came up).
    hello_sent: bool,
    /// This side takes early pads ([`early_inputs_setting`] when the client was made): announced in the hello (and to
    /// a Melee Unlocked peer in our build message reply); off, nothing is announced and a received 0xE1 is dropped.
    pub early_local: bool,
    /// Our build message reply (0xE0) went out on this link.
    build_sent: bool,
    /// Early pads received (port, target, pad), for the game thread ([`Client::take_early_pads`]). Not exported: a
    /// link hand-off happens before a match, where none is used.
    early_in: VecDeque<(u8, i32, [u8; 8])>,
    /// Early pad messages received and taken / dropped (the peer did not announce them, or this side has them off).
    pub early_received: u64,
    pub early_dropped: u64,
    /// When the last ENet ping for the displayed round trip went out (see [`Client::net_ping_us`]).
    last_probe_us: i64,
    /// This side offers proximity voice chat on this link (a YouGame match with voice on: [`Client::set_voice_offer`]).
    voice_offer: bool,
    /// Chat lines from the peer (the bytes after the 0xEC id), oldest first, for the chat service to take.
    chat_inbox: VecDeque<Vec<u8>>,
    /// The peer's latest valid skin message (0xDF) before the match launched; and whether the match has launched (later
    /// ones are ignored until the next game's select).
    peer_skins: Option<SkinsMsg>,
    /// This side's 0xDD and the peer's, the last of each.
    forms: [Option<FormsMsg>; 2],
    own_workshop: Option<String>,
    own_props: Option<String>,
    next_workshop: Option<SkinsMsg>,
    skins_closed: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ClientStats {
    pub pads_sent: u64,
    pub pads_received: u64,
    pub acks_sent: u64,
    pub acks_received: u64,
    pub max_queue: usize,
    /// Pad packets sent by [`Client::resend_pads`]: the unacked queue again, on a frame with no new local pad.
    pub pads_resent: u64,
    /// Voice frames sent, taken in, and dropped on the way in (crate::voice). Not part of the link hand-off.
    pub voice_sent: u64,
    pub voice_received: u64,
    pub voice_dropped: u64,
    /// Chat lines sent, held back because the peer never said it takes chat, taken in, and dropped on the way in (the
    /// peer never said it sends chat, a malformed packet, a full inbox). Not part of the link hand-off.
    pub chat_sent: u64,
    pub chat_withheld: u64,
    pub chat_received: u64,
    pub chat_dropped: u64,
}

impl Client {
    /// Bind on `tp`, connect to `remote` (the other player at port index `remote_port`).
    pub fn new(tp: Box<dyn Transport>, local_port: u8, remote: Addr, remote_port: u8) -> Client {
        let mut host = Host::new(tp, 10, 3);
        let first = host.connect(remote, 3, 0);
        let mut c = Client {
            host,
            local_port,
            status: Status::Initiated,
            remote: Remote {
                addr: remote,
                fallback: None,
                fallback_started: false,
                port: remote_port,
                links: first.into_iter().collect(),
                active: None,
                head_frame: 0,
                last_acked: 0,
                ack_timers: VecDeque::new(),
                ping_us: 0,
                last_timing: Timing { frame: 0, time_us: 0 },
                offsets: Vec::new(),
                offset_idx: 0,
                selections: None,
                build: None,
                hello: None,
            },
            local_queue: VecDeque::new(),
            has_game_started: false,
            in_game: false,
            next_selections: None,
            notes: VecDeque::new(),
            t0: Instant::now(),
            clock_us: None,
            started_at_us: 0,
            connect_timeout_ms: 8000,
            remote_checksums: BTreeMap::new(),
            remote_synced: None,
            local_synced: None,
            stats: ClientStats::default(),
            test_build_sent: false,
            hello_sent: false,
            early_local: early_inputs_setting(),
            build_sent: false,
            early_in: VecDeque::new(),
            early_received: 0,
            early_dropped: 0,
            last_probe_us: 0,
            voice_offer: false,
            chat_inbox: VecDeque::new(),
            peer_skins: None,
            forms: [None, None],
            own_workshop: None,
            own_props: None,
            next_workshop: None,
            skins_closed: false,
        };
        c.started_at_us = c.now_us();
        c
    }
    /// Hero's `public_fallbacks_`: the opponent's public address, connected to when the first address has not
    /// answered after 2 s (the LAN address of a player behind the same router).
    pub fn set_fallback(&mut self, a: Option<Addr>) {
        self.remote.fallback = a.filter(|f| *f != self.remote.addr);
    }

    /// The whole link for another process (`import`): the ENet host, the opponent's state and the notes not yet
    /// read. Nothing is sent: the opponent sees one link that goes on (Slippi Dolphin keeps one client from the select
    /// into the match and does not take a second connection after the first drops).
    pub fn export(&self) -> Vec<u8> {
        use crate::blob::W;
        let mut w = W::default();
        w.0.extend_from_slice(LINK_MAGIC);
        w.bytes(&self.host.export());
        w.i64(self.now_us());
        w.u8(self.local_port);
        w.u8(match self.status {
            Status::Initiated => 0,
            Status::Connected => 1,
            Status::Failed => 2,
            Status::Disconnected => 3,
        });
        let rm = &self.remote;
        w.addr(rm.addr);
        w.u8(rm.fallback.is_some() as u8);
        w.addr(rm.fallback.unwrap_or_default());
        w.u8(rm.fallback_started as u8);
        w.u8(rm.port);
        w.u32(rm.links.len() as u32);
        for &l in &rm.links {
            w.u32(l as u32);
        }
        w.u32(rm.active.map_or(u32::MAX, |a| a as u32));
        w.u32(rm.head_frame as u32);
        w.u32(rm.last_acked as u32);
        w.u32(rm.ack_timers.len() as u32);
        for t in &rm.ack_timers {
            w.u32(t.frame as u32);
            w.i64(t.time_us);
        }
        w.i64(rm.ping_us);
        w.u32(rm.last_timing.frame as u32);
        w.i64(rm.last_timing.time_us);
        w.u32(rm.offsets.len() as u32);
        for &o in &rm.offsets {
            w.u32(o as u32);
        }
        w.u32(rm.offset_idx as u32);
        fn sel(w: &mut crate::blob::W, s: Option<Selections>) {
            match s {
                Some(s) => {
                    w.u8(1);
                    w.bytes(&s.encode()[1..]);
                }
                None => w.u8(0),
            }
        }
        sel(&mut w, rm.selections);
        w.u32(self.local_queue.len() as u32);
        for (f, pad, cf, cs) in &self.local_queue {
            w.u32(*f as u32);
            w.0.extend_from_slice(pad);
            w.u32(*cf as u32);
            w.u32(*cs);
        }
        w.u8(self.has_game_started as u8);
        w.u8(self.in_game as u8);
        w.u32(self.notes.len() as u32);
        for n in &self.notes {
            match n {
                Note::Connected => w.u8(0),
                Note::Selections(s) => {
                    w.u8(1);
                    sel(&mut w, Some(*s));
                }
                Note::Pad { port, frame, pad } => {
                    w.u8(2);
                    w.u8(*port);
                    w.u32(*frame as u32);
                    w.0.extend_from_slice(pad);
                }
                Note::Checksum { port, frame, value } => {
                    w.u8(3);
                    w.u8(*port);
                    w.u32(*frame as u32);
                    w.u32(*value);
                }
                Note::Chat { port, id } => {
                    w.u8(4);
                    w.u8(*port);
                    w.u32(*id as u32);
                }
                Note::Disconnected { reason } => {
                    w.u8(5);
                    w.u32(*reason);
                }
            }
        }
        w.i64(self.started_at_us);
        w.i64(self.connect_timeout_ms);
        w.u32(self.remote_checksums.len() as u32);
        for (f, c) in &self.remote_checksums {
            w.u32(*f as u32);
            w.u32(*c);
        }
        let s = &self.stats;
        for v in [s.pads_sent, s.pads_received, s.acks_sent, s.acks_received, s.max_queue as u64, s.pads_resent] {
            w.u64(v);
        }
        w.i64(self.last_probe_us);
        // the peer's build message (0xE0), when one came: the match process starts from the select's link
        match &self.remote.build {
            Some(pb) => {
                w.u8(1);
                w.bytes(&pb.raw);
            }
            None => w.u8(0),
        }
        // our hello: sent already, and the peer's when one came
        w.u8(self.hello_sent as u8);
        match &self.remote.hello {
            Some(h) => {
                w.u8(1);
                w.bytes(&h.raw);
            }
            None => w.u8(0),
        }
        w.u8(self.early_local as u8);
        w.u8(self.build_sent as u8);
        // voice chat offered on this link (crate::voice)
        w.u8(self.voice_offer as u8);
        w.u32(self.chat_inbox.len() as u32);
        for m in &self.chat_inbox {
            w.bytes(m);
        }
        // the skin exchange (0xDF): closed or not, and the peer's message when one came (a blob from a build before
        // skins has neither)
        w.u8(self.skins_closed as u8);
        match &self.peer_skins {
            Some(m) => {
                w.u8(1);
                w.bytes(&m.encode());
            }
            None => w.u8(0),
        }
        w.bytes(self.own_workshop.as_deref().unwrap_or("").as_bytes());
        w.bytes(self.own_props.as_deref().unwrap_or("").as_bytes());
        self.forms.iter().for_each(|m| w.bytes(&m.as_ref().map(FormsMsg::encode).unwrap_or_default()));
        w.0
    }

    /// The link `export` wrote, going on over `tp` (a socket on the same local port). None for a malformed blob.
    pub fn import(tp: Box<dyn Transport>, b: &[u8]) -> Option<Client> {
        let b = b.strip_prefix(LINK_MAGIC)?;
        let mut r = crate::blob::R::new(b);
        let hb = r.bytes()?;
        let mut hr = crate::blob::R::new(&hb);
        let host = Host::import(tp, &mut hr)?;
        if !hr.done() {
            return None;
        }
        let now_us = r.i64()?;
        let local_port = r.u8()?;
        let status = match r.u8()? {
            0 => Status::Initiated,
            1 => Status::Connected,
            2 => Status::Failed,
            3 => Status::Disconnected,
            _ => return None,
        };
        fn sel(r: &mut crate::blob::R) -> Option<Option<Selections>> {
            Some(match r.u8()? {
                0 => None,
                _ => Some(Selections::decode(&mut PacketR::new(&r.bytes()?))?),
            })
        }
        fn pad(r: &mut crate::blob::R) -> Option<[u8; PAD_WIRE]> {
            let mut p = [0u8; PAD_WIRE];
            for v in p.iter_mut() {
                *v = r.u8()?;
            }
            Some(p)
        }
        let addr = r.addr()?;
        let has_fb = r.u8()? != 0;
        let fb = r.addr()?;
        let fallback_started = r.u8()? != 0;
        let port = r.u8()?;
        let mut links = Vec::new();
        for _ in 0..r.u32()? {
            links.push(r.u32()? as usize);
        }
        let active = Some(r.u32()?).filter(|&a| a != u32::MAX).map(|a| a as usize);
        let head_frame = r.u32()? as i32;
        let last_acked = r.u32()? as i32;
        let mut ack_timers = VecDeque::new();
        for _ in 0..r.u32()? {
            ack_timers.push_back(Timing { frame: r.u32()? as i32, time_us: r.i64()? });
        }
        let ping_us = r.i64()?;
        let last_timing = Timing { frame: r.u32()? as i32, time_us: r.i64()? };
        let mut offsets = Vec::new();
        for _ in 0..r.u32()? {
            offsets.push(r.u32()? as i32);
        }
        let offset_idx = r.u32()? as usize;
        let selections = sel(&mut r)?;
        let mut local_queue = VecDeque::new();
        for _ in 0..r.u32()? {
            local_queue.push_back((r.u32()? as i32, pad(&mut r)?, r.u32()? as i32, r.u32()?));
        }
        let has_game_started = r.u8()? != 0;
        let in_game = r.u8()? != 0;
        let mut notes = VecDeque::new();
        for _ in 0..r.u32()? {
            notes.push_back(match r.u8()? {
                0 => Note::Connected,
                1 => Note::Selections(sel(&mut r)??),
                2 => Note::Pad { port: r.u8()?, frame: r.u32()? as i32, pad: pad(&mut r)? },
                3 => Note::Checksum { port: r.u8()?, frame: r.u32()? as i32, value: r.u32()? },
                4 => Note::Chat { port: r.u8()?, id: r.u32()? as i32 },
                5 => Note::Disconnected { reason: r.u32()? },
                _ => return None,
            });
        }
        let started_at_us = r.i64()?;
        let connect_timeout_ms = r.i64()?;
        let mut remote_checksums = BTreeMap::new();
        for _ in 0..r.u32()? {
            let f = r.u32()? as i32;
            remote_checksums.insert(f, r.u32()?);
        }
        let stats = ClientStats { pads_sent: r.u64()?, pads_received: r.u64()?, acks_sent: r.u64()?, acks_received: r.u64()?, max_queue: r.u64()? as usize, pads_resent: r.u64()?, ..Default::default() };
        let last_probe_us = r.i64()?;
        let mut build = None;
        if !r.done() && r.u8()? == 1 {
            build = PeerBuild::parse(&r.bytes()?);
        }
        let (mut hello_sent, mut hello) = (false, None);
        if !r.done() {
            hello_sent = r.u8()? != 0;
            if r.u8()? == 1 {
                hello = OurHello::decode(&r.bytes()?);
            }
        }
        // early inputs as the select's client announced them (a blob without it: as this process's setting)
        let (mut early_local, mut build_sent) = (early_inputs_setting(), false);
        if !r.done() {
            early_local = r.u8()? != 0;
            build_sent = r.u8()? != 0;
        }
        // voice chat offered (a blob from a build before voice has none)
        let voice_offer = !r.done() && r.u8()? != 0;
        // chat lines not taken yet (a blob from a build before chat has none)
        let mut chat_inbox = VecDeque::new();
        if !r.done() {
            for _ in 0..r.u32()?.min(64) {
                chat_inbox.push_back(r.bytes()?);
            }
        }
        let (mut skins_closed, mut peer_skins) = (false, None);
        if !r.done() {
            skins_closed = r.u8()? != 0;
            if r.u8()? != 0 {
                peer_skins = Some(SkinsMsg::decode(&r.bytes()?)?);
            }
        }
        let own_workshop = if r.done() {
            None
        } else {
            String::from_utf8(r.bytes()?).ok().filter(|s| !s.is_empty() && s.len() <= MAX_WORKSHOP_BYTES)
        };
        let own_props = if r.done() {
            None
        } else {
            String::from_utf8(r.bytes()?).ok().filter(|s| !s.is_empty() && s.len() <= MAX_PROPS_BYTES)
        };
        let mut forms = [None, None];
        if !r.done() {
            for m in &mut forms {
                *m = FormsMsg::decode(&r.bytes()?);
            }
        }
        if !r.done() {
            return None;
        }
        if let (Some(pb), Some(h)) = (&build, BUILD_HOOK.get()) {
            h(port, pb);
        }
        if let Some(h) = &hello {
            eprintln!("slippi: the peer runs our build ({}; carried over with the link)", h.describe());
        }
        Some(Client {
            host,
            local_port,
            status,
            remote: Remote { addr, fallback: has_fb.then_some(fb), fallback_started, port, links, active, head_frame, last_acked, ack_timers, ping_us, last_timing, offsets, offset_idx, selections, build, hello },
            local_queue,
            has_game_started,
            in_game,
            next_selections: None,
            notes,
            // the client clock continues from the exporter's
            t0: Instant::now().checked_sub(std::time::Duration::from_micros(now_us.max(0) as u64))?,
            clock_us: None,
            started_at_us,
            connect_timeout_ms,
            remote_checksums,
            remote_synced: None,
            local_synced: None,
            stats,
            test_build_sent: true,
            hello_sent,
            early_local,
            build_sent,
            early_in: VecDeque::new(),
            early_received: 0,
            early_dropped: 0,
            last_probe_us,
            voice_offer,
            chat_inbox,
            peer_skins,
            forms,
            own_workshop,
            own_props,
            next_workshop: None,
            skins_closed,
        })
    }

    pub fn set_clock_us(&mut self, f: Box<dyn Fn() -> i64>) {
        self.clock_us = Some(f);
        self.started_at_us = self.now_us();
    }
    fn now_us(&self) -> i64 {
        match &self.clock_us {
            Some(f) => f(),
            None => self.t0.elapsed().as_micros() as i64,
        }
    }
    /// Slippi's ping (pad to pad-ack): what the time offset uses, so it keeps each side's wait for its frame poll.
    pub fn ping_us(&self) -> i64 {
        self.remote.ping_us
    }
    /// The network round trip for display and logs (0 until measured): ENet pings, timed from when each ack
    /// landed, with the echo moved forward by the peer's hold when the peer is this engine (Slippi Dolphin
    /// services ENet on its own thread, so its hold is already small). Never used for game timing.
    pub fn net_ping_us(&self) -> i64 {
        self.remote.active.and_then(|l| self.host.peers.get(l)).map_or(0, |p| (p.net_rtt * 1000.0) as i64)
    }
    pub fn remote_selections(&self) -> Option<Selections> {
        self.remote.selections
    }
    pub fn last_acked(&self) -> i32 {
        self.remote.last_acked
    }
    pub fn next_note(&mut self) -> Option<Note> {
        self.notes.pop_front()
    }

    /// Is a pad with a press among the notes? (For a test that needs one to be early.)
    pub fn press_waits(&self) -> bool {
        self.notes.iter().any(|n| matches!(n, Note::Pad { pad, .. } if pad[..8] != [0; 8]))
    }

    fn send_to_active(&mut self, data: &[u8], channel: u8, reliable: bool) {
        if let Some(p) = self.remote.active {
            self.host.send(p, channel, data, reliable);
        }
    }
    /// `Send`: pads, acks and suggestions unsequenced on channel 1; the rest reliable on channel 0.
    pub fn send(&mut self, data: &[u8]) {
        let unseq = matches!(data.first(), Some(&MSG_PAD) | Some(&MSG_PAD_ACK) | Some(&MSG_PAD_SUGGESTION));
        self.send_to_active(data, if unseq { 1 } else { 0 }, !unseq);
    }

    /// The peer's parsed build message, if one came (None: stock Slippi Dolphin or another client).
    pub fn remote_build(&self) -> Option<&PeerBuild> {
        self.remote.build.as_ref()
    }

    /// The peer's [`OurHello`] for this session, if one came.
    pub fn peer_hello(&self) -> Option<&OurHello> {
        self.remote.hello.as_ref()
    }

    /// The peer runs our build and announced every bit of `feature` (`0`: our build at all). False for stock Slippi
    /// Dolphin, Melee Unlocked, and before the peer's hello arrived (it comes right after the link is up, on the
    /// reliable channel, so it is in before any selections the peer sends). Only logged today: later bracket features
    /// gate on it and fall back to today's flow when it is false.
    pub fn peer_is_ours(&self, feature: u32) -> bool {
        self.remote.hello.as_ref().is_some_and(|h| h.has(feature))
    }

    /// Once per session, when the link comes up (before any selections or pads): our hello, reliable on channel 0.
    /// A stock peer only logs an unknown id. `MELEE_NP_TEST_NO_HELLO` (tests) keeps it back, so that side looks like
    /// a stock peer to the other.
    fn send_hello(&mut self) {
        if self.hello_sent {
            return;
        }
        self.hello_sent = true;
        if std::env::var_os("MELEE_NP_TEST_NO_HELLO").is_some() {
            eprintln!("slippi: TEST: not sending our hello (MELEE_NP_TEST_NO_HELLO)");
            return;
        }
        let feats = our_features() | if self.early_local { FEAT_EARLY_INPUTS } else { 0 } | if chat_offered() { FEAT_CHAT } else { 0 } | if self.voice_offer { FEAT_VOICE } else { 0 };
        let b = OurHello::encode(self.local_port, feats);
        self.send(&b);
    }

    /// The peer takes this side's early pads: its build message set capability bit 0 (Melee Unlocked) or its hello set
    /// [`FEAT_EARLY_INPUTS`] (our build). False for stock Slippi Dolphin and until one of those arrived.
    pub fn peer_takes_early(&self) -> bool {
        self.remote.build.as_ref().is_some_and(|b| b.caps.is_some_and(|c| c & MU_CAP_EARLY_INPUTS != 0)) || self.peer_is_ours(FEAT_EARLY_INPUTS)
    }

    /// Early inputs both ways on this link: this side has them on and the peer announced them.
    pub fn early_both(&self) -> bool {
        self.early_local && self.peer_takes_early()
    }

    /// The sampler thread's send path for this match's link: None unless [`Self::early_both`], the link is up and the
    /// transport can send from another thread.
    pub fn early_tx(&self) -> Option<EarlyTx> {
        if !self.early_both() || self.status != Status::Connected {
            return None;
        }
        let tx = self.host.unseq_sender(self.remote.active?, 1)?;
        Some(EarlyTx { tx, port: self.local_port })
    }

    /// The ENet link the pads use now (an [`EarlyTx`] made for another one sends into nothing).
    pub fn active_link(&self) -> Option<usize> {
        self.remote.active
    }

    /// The early pads that came in since the last call (port, online target frame, pad bytes).
    pub fn take_early_pads(&mut self) -> impl Iterator<Item = (u8, i32, [u8; 8])> + '_ {
        self.early_in.drain(..)
    }

    /// A Melee Unlocked peer announced itself: answer with our build message once per link, so it sends us its early
    /// pads (and takes ours) and its chat lines. Only while early inputs or chat are on here (else there is nothing to
    /// announce), and never to a peer that runs our build (its hello says so; our builds use the hello bits instead).
    fn send_build_reply(&mut self) {
        if self.build_sent || !(self.early_local || chat_offered() || self.voice_offer) || self.remote.hello.is_some() || self.remote.active.is_none() {
            return;
        }
        if std::env::var_os("MELEE_NP_TEST_NO_BUILD_MESSAGE").is_some() {
            eprintln!("slippi: TEST: not answering the peer's build message (MELEE_NP_TEST_NO_BUILD_MESSAGE)");
            self.build_sent = true;
            return;
        }
        self.build_sent = true;
        let b = mu_build_reply(self.local_port, self.early_local, chat_offered(), self.voice_offer);
        let what: Vec<&str> = [(self.early_local, "early inputs"), (chat_offered(), "chat"), (self.voice_offer, "voice")].iter().filter(|x| x.0).map(|x| x.1).collect();
        eprintln!("slippi: answering the Melee Unlocked build message: {} taken", what.join(", "));
        self.send(&b);
    }

    /// The active link changed before the match: the hello may have gone down with the old link (ENet drops a peer's
    /// unacked reliable packets with it), so it goes out again on the new one. The peer ignores a repeat.
    fn resend_hello(&mut self) {
        if self.hello_sent && !self.in_game && self.remote.active.is_some() {
            self.hello_sent = false;
            self.send_hello();
            if self.build_sent {
                self.build_sent = false;
                self.send_build_reply();
            }
        }
    }

    /// Test only, off unless `MELEE_NP_TEST_SEND_BUILD` is set: once, send a synthetic 0xE0 as Hero's build would
    /// (`1`: a Source Port, retail; `mod`: a Source Port running a mod; `static`: a Static Recomp; any other value: hex
    /// bytes of the whole packet).
    fn test_send_build(&mut self) {
        let Ok(v) = std::env::var("MELEE_NP_TEST_SEND_BUILD") else { return };
        if self.test_build_sent || v.is_empty() {
            return;
        }
        self.test_build_sent = true;
        let mk = |mod_view: bool, caps: u8| {
            let (fp, name) = if mod_view { ("0123456789abcdef0123456789abcdef", "TestMod") } else { ("", "") };
            let mut p = vec![MSG_MU_BUILD, b'M', b'U', b'B', 1, self.local_port, mod_view as u8, fp.len() as u8];
            p.extend_from_slice(fp.as_bytes());
            p.push(name.len() as u8);
            p.extend_from_slice(name.as_bytes());
            p.extend_from_slice(&[caps, 0]);
            p
        };
        let p = match v.as_str() {
            "1" => mk(false, 3),
            "mod" => mk(true, 3),
            "static" => mk(false, 6),
            h => (0..h.len() / 2).filter_map(|i| u8::from_str_radix(h.get(i * 2..i * 2 + 2)?, 16).ok()).collect(),
        };
        eprintln!("slippi: TEST: sending a synthetic build message ({} bytes)", p.len());
        self.send(&p);
    }

    /// `SetMatchSelections`.
    pub fn set_match_selections(&mut self, mut s: Selections) {
        self.test_send_build();
        s.player_idx = self.local_port;
        let b = s.encode();
        self.send(&b);
    }
    /// The remote player's port on this link.
    pub fn remote_port(&self) -> u8 {
        self.remote.port
    }

    /// The peer said it takes chat lines: its build message carried [`CAPS4_CHAT`] (Melee Unlocked) or its hello set
    /// [`FEAT_CHAT`] (our build). False for stock Slippi Dolphin and until one of those arrived.
    pub fn peer_takes_chat(&self) -> bool {
        self.remote.build.as_ref().is_some_and(PeerBuild::takes_chat) || self.peer_is_ours(FEAT_CHAT)
    }

    /// One chat line (the [`crate::chat_wire`] bytes, without the id): sent reliable on channel 0 only to a peer that
    /// takes chat and only while the link is up. False when it was held back.
    pub fn send_mu_chat(&mut self, msg: &[u8]) -> bool {
        if !self.peer_takes_chat() || self.remote.active.is_none() || msg.len() + 1 < MU_CHAT_MIN || msg.len() + 1 > MU_CHAT_MAX {
            self.stats.chat_withheld += 1;
            return false;
        }
        let mut b = Vec::with_capacity(msg.len() + 1);
        b.push(MSG_MU_CHAT);
        b.extend_from_slice(msg);
        self.send(&b);
        self.stats.chat_sent += 1;
        true
    }

    /// The next chat line the peer sent (the bytes after the id), oldest first.
    pub fn take_mu_chat(&mut self) -> Option<Vec<u8>> {
        self.chat_inbox.pop_front()
    }

    /// This side's skin message (0xDF): sent reliable on channel 0 only to a peer whose hello set [`FEAT_SKINS`], only
    /// while the link is up and before the match launched. False when held back (a stock or Melee Unlocked peer never
    /// gets one).
    pub fn send_our_skins(&mut self, m: &SkinsMsg) -> bool {
        if self.skins_closed {
            return false;
        }
        // The local side uses its frozen selection with legacy peers as well.
        self.own_workshop.clone_from(&m.fx);
        self.own_props.clone_from(&m.props);
        if our_features() & FEAT_SKINS == 0 || !self.peer_is_ours(FEAT_SKINS) || self.remote.active.is_none() {
            return false;
        }
        let strip_fx = m.fx.is_some() && !self.workshop_peer();
        let strip_props = m.props.is_some() && !self.props_peer();
        let packet = if strip_fx || strip_props {
            let mut filtered = m.clone();
            if strip_fx {
                filtered.fx = None;
            }
            if strip_props {
                filtered.props = None;
            }
            filtered.encode()
        } else {
            m.encode()
        };
        self.send(&packet);
        true
    }

    /// This side's forms, to a peer that takes them; both sides then know what the other has. False: not sent.
    pub fn send_our_forms(&mut self, m: FormsMsg) -> bool {
        let takes = our_features() & FEAT_FORMS != 0 && self.peer_is_ours(FEAT_FORMS) && self.remote.active.is_some();
        if takes {
            self.send(&m.encode());
        }
        self.forms[0] = takes.then_some(m);
        takes
    }

    /// The last message of this side and of the peer.
    pub fn forms(&self) -> &[Option<FormsMsg>; 2] {
        &self.forms
    }

    fn workshop_peer(&self) -> bool {
        our_features() & FEAT_WORKSHOP != 0 && self.peer_is_ours(FEAT_WORKSHOP)
    }

    fn props_peer(&self) -> bool {
        our_features() & FEAT_PROPS != 0 && self.peer_is_ours(FEAT_PROPS)
    }

    pub fn own_workshop(&self) -> Option<&str> {
        self.own_workshop.as_deref()
    }

    pub fn own_props(&self) -> Option<&str> {
        self.own_props.as_deref()
    }

    /// The peer's latest valid skin message before the match launched (None: none came, or a stock / Melee Unlocked
    /// peer).
    pub fn peer_skins(&self) -> Option<SkinsMsg> {
        self.peer_skins.clone()
    }

    /// The match launched: 0xDF messages are ignored until the next game's select ([`Client::end_game`]).
    pub fn close_skins(&mut self) {
        self.skins_closed = true;
    }

    pub fn send_chat(&mut self, id: i32) {
        let b = PacketW::default().u8(MSG_CHAT_MESSAGE).i32(id).u8(self.local_port).0;
        self.send(&b);
    }

    /// `StartSlippiGame`: a new game's pad state.
    pub fn start_game(&mut self) {
        self.skins_closed = true;
        self.has_game_started = false;
        self.in_game = true;
        self.next_selections = None;
        self.next_workshop = None;
        self.local_queue.clear();
        let now = self.now_us();
        self.remote.last_timing = Timing { frame: 0, time_us: now };
        self.remote.last_acked = 0;
        self.remote.ack_timers.clear();
    }

    /// The match is over and the link stays for the set's next game (Slippi Dolphin keeps one client through a Direct
    /// set): the next selections are the opponent's next lock-in, not a restarted peer, and the opponent's link going
    /// down is no longer the match's.
    /// The opponent's next lock-in arrived during this match and is held: its game is over and it is on its select.
    pub fn has_next_selections(&self) -> bool {
        self.next_selections.is_some()
    }

    pub fn end_game(&mut self) {
        self.in_game = false;
        // the next game's select: a fresh skin exchange
        self.skins_closed = false;
        self.peer_skins = None;
        self.own_workshop = None;
        self.own_props = None;
        if let Some(s) = self.next_selections.take() {
            self.accept_selections(s);
        }
    }

    /// The opponent's selections on the select (`SLIPPI_MATCH_SELECTIONS` in `OnData`: merged, the pad state reset
    /// for the next game).
    fn accept_selections(&mut self, s: Selections) {
        // a fighter, colour, port, team or stage outside the online set: the match is refused (the link closes)
        if let Err(e) = crate::validate::validate_selections(&s) {
            eprintln!("slippi: the opponent's selections were refused ({e}); disconnecting");
            self.disconnect(REASON_BAD_SELECTIONS);
            self.notes.push_back(Note::Disconnected { reason: REASON_BAD_SELECTIONS });
            return;
        }
        if s.is_character_selected {
            if let Some(m) = self.next_workshop.take() {
                if (m.port, m.character, m.colour) == (s.player_idx, s.character_id, s.character_color) {
                    self.peer_skins = Some(m);
                }
            }
        }
        self.remote.selections = Some(s);
        self.has_game_started = false;
        self.remote.head_frame = 0;
        // a set's next game: the last game's checksums are not this one's (its frames start again at 1)
        self.remote_checksums.clear();
        self.notes.push_back(Note::Selections(s));
    }

    /// `SendSyncedGameState`: remember and send this side's recovery state (reliable, channel 0).
    pub fn send_synced_state(&mut self, m: SyncedMsg) {
        let b = m.encode();
        self.local_synced = Some(m);
        self.send(&b);
    }

    /// `GetDesyncRecoveryState`: the merged state once the peer's synced state for the same game has arrived
    /// (`Ok(None)`: still waiting), `Err` when the two cannot be reconciled (Slippi drops the connection).
    pub fn recovery_state(&self) -> Result<Option<melee_core::slippi_online::SyncedState>, &'static str> {
        let Some(l) = &self.local_synced else { return Ok(None) };
        match &self.remote_synced {
            Some(r) if r.game_idx == l.game_idx && r.tiebreak_idx == l.tiebreak_idx => melee_core::slippi_online::merge_recovery(&l.state, &[r.state]).map(Some),
            _ => Ok(None),
        }
    }

    /// `SendSlippiPad`: queue the local pad for `frame` (with the finalized checksum it carries) and send every
    /// unacked pad, newest first.
    pub fn send_pad(&mut self, frame: i32, pad: [u8; PAD_WIRE], checksum_frame: i32, checksum: u32) {
        if matches!(self.status, Status::Failed | Status::Disconnected) {
            return;
        }
        self.local_queue.push_front((frame, pad, checksum_frame, checksum));
        if self.send_local_queue() {
            self.stats.max_queue = self.stats.max_queue.max(self.local_queue.len());
            self.stats.pads_sent += 1;
        }
    }

    /// `SendSlippiPad(nullptr)`: send the unacked pads again with no new one. The game calls it on every frame it
    /// stalls waiting for the peer (Slippi's skipped frame, a full rollback window, past its last frame), as the
    /// game's stalled frame does in Slippi Dolphin: pads are unsequenced and unreliable, so a lost newest packet is
    /// only repaired by a later packet carrying the queue.
    pub fn resend_pads(&mut self) {
        if matches!(self.status, Status::Failed | Status::Disconnected) {
            return;
        }
        if self.send_local_queue() {
            self.stats.pads_resent += 1;
        }
    }

    /// Drop the acked pads (and any older than the 128-frame window), then send the rest as one pad packet, newest
    /// first, with its send timing and ack timer (a resend's too, as in Slippi Dolphin). False when nothing is left
    /// unacked.
    fn send_local_queue(&mut self) -> bool {
        // a match's first pads wait until the opponent has our selections (acked, or its own pads are in): its select
        // acks and drops a pad that comes ahead of them, and an acked pad never goes out again
        if self.remote.head_frame == 0 && self.remote.active.is_some_and(|l| self.host.unacked(l, 0)) {
            return false;
        }
        let Some(cur) = self.local_queue.front().map(|q| q.0) else { return false };
        let min_ack = self.remote.last_acked.max(cur - 128);
        while self.local_queue.back().map_or(false, |b| b.0 < min_ack) {
            self.local_queue.pop_back();
        }
        let Some(f) = self.local_queue.front() else { return false };
        let m = PadMsg { frame: f.0, port: self.local_port, checksum_frame: f.2, checksum: f.3, pads: self.local_queue.iter().map(|q| q.1).collect() };
        let b = m.encode();
        self.send(&b);
        let now = self.now_us();
        self.has_game_started = true;
        self.remote.last_timing = Timing { frame: m.frame, time_us: now };
        self.remote.ack_timers.push_back(Timing { frame: m.frame, time_us: now });
        true
    }

    /// Put the queued datagrams on the wire now (`enet_host_flush`) instead of at the next `poll`: called right
    /// after the frame's pads are queued so they do not wait out a tick.
    pub fn flush(&mut self) {
        self.host.flush();
    }

    /// `CalcTimeOffsetUs`: the mean of the middle third of the sorted samples (positive: we are ahead).
    pub fn time_offset_us(&self) -> i32 {
        let mut b = self.remote.offsets.clone();
        if b.is_empty() {
            return 0;
        }
        b.sort_unstable();
        let n = b.len();
        let off = n / 3;
        let end = n - off;
        if end <= off {
            return 0;
        }
        let sum: i64 = b[off..end].iter().map(|&x| x as i64).sum();
        (sum / (end - off) as i64) as i32
    }

    /// Run the network: every waiting ENet event, then the connect timeout. Call once per frame or more often.
    pub fn poll(&mut self) {
        while let Some(ev) = self.host.service() {
            if std::env::var_os("MELEE_NP_DEBUG").is_some() && !matches!(ev, Event::Receive { .. }) {
                eprintln!("np-debug t={}ms {:?} active={:?} links={:?} status={:?}", self.now_us() / 1000, ev, self.remote.active, self.remote.links, self.status);
            }
            match ev {
                Event::Connect { peer, .. } => self.on_connect(peer),
                Event::Disconnect { peer, data } => self.on_disconnect(peer, data),
                Event::Receive { peer, data, .. } => self.on_data(peer, &data),
            }
        }
        // an ENet ping every 250 ms (queued, it goes out with the next flush): the round trip on display
        if self.clock_us.is_none() && self.status == Status::Connected {
            let now = self.now_us();
            if now - self.last_probe_us >= 250_000 {
                if let Some(l) = self.remote.active {
                    self.host.ping(l);
                    self.last_probe_us = now;
                }
            }
        }
        // Hero's public_fallback_due: 2 s with no link to the first address, the public one as well
        if self.status == Status::Initiated && !self.remote.fallback_started && (self.now_us() - self.started_at_us) / 1000 >= 2000 {
            if let Some(f) = self.remote.fallback {
                self.remote.fallback_started = true;
                eprintln!("slippi: LAN connection pending; trying public address fallback");
                if let Some(l) = self.host.connect(f, 3, 0) {
                    self.remote.links.push(l);
                }
            }
        }
        if self.status == Status::Initiated && (self.now_us() - self.started_at_us) / 1000 >= self.connect_timeout_ms {
            self.status = Status::Failed;
        }
        self.pump_voice();
    }

    /// This side offers voice chat on this link: set before the link comes up (its build message goes with the hello).
    /// Only the online select's YouGame side sets it, and only while the player has voice chat on; a Slippi link never
    /// does, so nothing is announced, sent or accepted there.
    pub fn set_voice_offer(&mut self, on: bool) {
        self.voice_offer = on;
    }
    pub fn voice_offered(&self) -> bool {
        self.voice_offer
    }
    /// Voice runs on this link: this side offered it, and the peer's build message carried the voice bit (Melee
    /// Unlocked) or its hello [`FEAT_VOICE`] (our build).
    pub fn voice_on(&self) -> bool {
        self.voice_offer
            && (self.remote.build.as_ref().and_then(|b| crate::voice::caps4_of(&b.raw)).is_some_and(|c| c & crate::voice::CAPS4_VOICE != 0) || self.peer_is_ours(FEAT_VOICE))
    }

    /// Each poll of a voiced, live link: the session stays on, and the frames this player said go out, unreliable on
    /// the pads' channel (a lost one is concealed by the listener; none ever holds up a pad).
    fn pump_voice(&mut self) {
        if !self.voice_on() || self.status != Status::Connected || self.remote.active.is_none() {
            return;
        }
        crate::voice::session_touch(self.local_port);
        for f in crate::voice::take_outbound() {
            let mut b = Vec::with_capacity(f.len() + 1);
            b.push(crate::voice::MSG_MU_VOICE);
            b.extend_from_slice(&f);
            self.send_to_active(&b, 1, false);
            self.stats.voice_sent += 1;
        }
    }

    fn on_connect(&mut self, peer: usize) {
        // only the expected player may join: as Slippi Dolphin and Hero match a connecting peer, its exact address,
        // else the same host (a NAT that maps the opponent's port anew for us: its CONNECT comes from another port
        // than matchmaking named), else the public fallback's host. Before the link is up only.
        let a = self.host.peers[peer].addr;
        let same_host = |b: Addr| b.ip == a.ip && b.ip6 == a.ip6;
        let known = a == self.remote.addr || (self.remote.active.is_none() && (same_host(self.remote.addr) || self.remote.fallback.is_some_and(same_host)));
        if !known {
            self.host.disconnect(peer, 0);
            return;
        }
        // Slippi's disablePacketThrottleDrops: deceleration 0
        self.host.throttle_configure(peer, crate::enet::THROTTLE_INTERVAL, crate::enet::THROTTLE_ACCELERATION, 0);
        if !self.remote.links.contains(&peer) {
            self.remote.links.push(peer);
        }
        if self.remote.active.is_none() {
            // the link is up: our own CONNECT still being retried to the same address (it went out before the peer
            // was listening, so ENet resends it with backoff at ~0.5, 1.5, 3.5, 7.5 s...) is dropped silently,
            // else a late resend opens a second link mid-match that the duplicate-link rule then disconnects
            for l in 0..self.host.peers.len() {
                let la = self.host.peers[l].addr;
                if l != peer && self.host.peers[l].state == PeerState::Connecting && (la == self.remote.addr || Some(la) == self.remote.fallback) {
                    self.host.reset_peer(l);
                    self.remote.links.retain(|&x| x != l);
                }
            }
            self.remote.active = Some(peer);
            self.remote.addr = a;
            if self.status == Status::Initiated {
                self.status = Status::Connected;
                self.notes.push_back(Note::Connected);
                self.send_hello();
            }
        }
    }

    fn live_links(&self) -> usize {
        self.remote.links.iter().filter(|&&l| self.host.peers[l].state == PeerState::Connected).count()
    }

    fn on_disconnect(&mut self, peer: usize, data: u32) {
        self.remote.links.retain(|&l| l != peer);
        // in a match the link the pads use going down ends the session, as in Slippi (its in-game DISCONNECT event): a
        // second link to the same address is then a different remote process (a restarted peer), not a fallback
        if self.remote.active == Some(peer) && self.in_game {
            self.remote.active = None;
        } else if self.remote.active == Some(peer) {
            self.remote.active = self.remote.links.iter().copied().find(|&l| self.host.peers[l].state == PeerState::Connected);
            self.resend_hello();
        }
        if self.remote.active.is_none() && self.status == Status::Connected {
            // once: the peer's DISCONNECT (its reason word), or ENet's timeout (0: a dead process, ~5-7 s on a fast link)
            eprintln!("slippi: the opponent's link is down (reason {data}{})", if self.in_game { ", in a match" } else { "" });
            self.status = Status::Disconnected;
            self.notes.push_back(Note::Disconnected { reason: data });
        }
    }

    fn on_data(&mut self, peer: usize, b: &[u8]) {
        let Some(&id) = b.first() else { return };
        let mut r = PacketR::new(b);
        r.o = 1;
        match id {
            MSG_PAD => {
                let now = self.now_us();
                let Some(m) = PadMsg::decode(b) else { return };
                // (nor any before the opponent's selections: not acked, they come again; see `send_local_queue`)
                if m.port != self.remote.port || self.remote.selections.is_none() {
                    return;
                }
                // duplicate links: the lower port keeps the link the pads arrive on and drops the others
                if self.live_links() > 1 && self.local_port < m.port {
                    if self.remote.active != Some(peer) {
                        self.remote.active = Some(peer);
                        self.resend_hello();
                    }
                    for l in self.remote.links.clone() {
                        if l != peer && self.host.peers[l].state == PeerState::Connected {
                            self.host.disconnect(l, 0);
                        }
                    }
                }
                let rm = &mut self.remote;
                let mut timing = rm.last_timing;
                if !self.has_game_started {
                    timing = Timing { frame: 0, time_us: now };
                }
                let send_time = now - rm.ping_us / 2;
                let off = (send_time - timing.time_us) * melee_core::dbgenv::speed() as i64 + FRAME_US * (timing.frame - m.frame) as i64;
                if rm.offsets.len() < OFFSET_SAMPLES {
                    rm.offsets.push(off as i32);
                } else {
                    rm.offsets[rm.offset_idx] = off as i32;
                }
                rm.offset_idx = (rm.offset_idx + 1) % OFFSET_SAMPLES;
                let to_copy = m.frame as i64 - rm.head_frame as i64;
                if to_copy > m.pads.len() as i64 || to_copy > MAX_PADS_PER_PACKET {
                    return;
                }
                for i in (0..to_copy.max(0)).rev() {
                    let f = m.frame - i as i32;
                    self.notes.push_back(Note::Pad { port: m.port, frame: f, pad: m.pads[i as usize] });
                    self.stats.pads_received += 1;
                }
                if to_copy > 0 {
                    rm.head_frame = m.frame;
                }
                self.remote_checksums.insert(m.checksum_frame, m.checksum);
                self.notes.push_back(Note::Checksum { port: m.port, frame: m.checksum_frame, value: m.checksum });
                if to_copy > 0 {
                    let a = encode_ack(m.frame, self.local_port);
                    self.host.send(peer, 2, &a, false);
                    self.stats.acks_sent += 1;
                }
            }
            MSG_PAD_ACK => {
                let (Some(frame), Some(port)) = (r.i32(), r.u8()) else { return };
                if port != self.remote.port {
                    return;
                }
                self.stats.acks_received += 1;
                let now = self.now_us();
                let rm = &mut self.remote;
                rm.last_acked = rm.last_acked.max(frame);
                while rm.ack_timers.front().map_or(false, |t| t.frame < frame) {
                    rm.ack_timers.pop_front();
                }
                if rm.ack_timers.front().map_or(false, |t| t.frame == frame) {
                    let t = rm.ack_timers.pop_front().unwrap();
                    rm.ping_us = now - t.time_us;
                }
            }
            MSG_MATCH_SELECTIONS => {
                let Some(s) = Selections::decode(&mut r) else { return };
                if s.player_idx != self.remote.port {
                    return;
                }
                if self.in_game && self.remote.active == Some(peer) {
                    // the opponent's next lock-in on this match's link: its match is over and it is back on its select
                    // (Slippi Dolphin merges selections whenever they come, SlippiNetplay.cpp OnData
                    // SLIPPI_MATCH_SELECTIONS, and its Unranked/Direct VSSceneDecide goes straight back to the CSS with
                    // the link kept). Not a restarted peer: held for the end of this side's match
                    if self.next_selections.is_none() {
                        eprintln!("slippi: the opponent locked in for the next game before this match was over; held for the select");
                    }
                    self.next_selections = Some(s);
                    return;
                }
                if self.in_game {
                    // selections in a match on another link: the remote is a new process starting its own match (a
                    // restart on the same address, a new ENet connection); this match's peer is gone
                    for l in self.remote.links.clone() {
                        self.host.disconnect(l, 0);
                    }
                    self.remote.active = None;
                    if self.status == Status::Connected {
                        self.status = Status::Disconnected;
                        self.notes.push_back(Note::Disconnected { reason: REASON_PEER_RESTARTED });
                    }
                    return;
                }
                self.accept_selections(s);
            }
            MSG_CHAT_MESSAGE => {
                if let (Some(id), Some(port)) = (r.i32(), r.u8()) {
                    self.notes.push_back(Note::Chat { port, id });
                }
            }
            MSG_SYNCED_STATE => {
                if let Some(m) = SyncedMsg::decode(b).filter(|m| m.port == self.remote.port) {
                    self.remote_synced = Some(m);
                }
            }
            MSG_MU_BUILD => {
                // receive only; a bad or unknown message is ignored, never an error
                if let Some(pb) = PeerBuild::parse(b) {
                    if self.remote.build.as_ref() != Some(&pb) {
                        if let Some(h) = BUILD_HOOK.get() {
                            h(self.remote.port, &pb);
                        }
                        self.remote.build = Some(pb);
                    }
                    if self.remote.build.as_ref().is_some_and(|b| b.version == 1) {
                        self.send_build_reply();
                    }
                }
            }
            MSG_MU_EARLY_PAD => {
                // taken only from the remote player's port, from a peer that announced early inputs, and only while
                // this side uses them (Melee Unlocked's rule); anything else is dropped without a word
                match decode_early_pad(b) {
                    Some((port, target, pad)) if port == self.remote.port && self.early_both() => {
                        self.early_received += 1;
                        if self.early_in.len() < 64 {
                            self.early_in.push_back((port, target, pad));
                        }
                    }
                    _ => self.early_dropped += 1,
                }
            }
            crate::voice::MSG_MU_VOICE => {
                // only on a voiced link (Hero: only from a peer whose build announced voice, only while this side has it
                // on), only the match's peer, only its own port; Melee Unlocked's version 2 hello is not played
                let Some(f) = crate::voice::wire::decode(&b[1..]) else { return };
                if !self.voice_on() || !self.remote.links.contains(&peer) || f.player != self.remote.port || f.flags & crate::voice::wire::FLAG_HELLO != 0 {
                    self.stats.voice_dropped += 1;
                    return;
                }
                self.stats.voice_received += 1;
                crate::voice::deliver(f.player, f.sequence, f.flags, f.opus);
            }
            MSG_MU_CHAT => {
                // only from the match's peer and only once its build message said it takes chat (Melee Unlocked's
                // rule): a peer that never announced chat is never read
                let ok = b.len() >= MU_CHAT_MIN && b.len() <= MU_CHAT_MAX && &b[1..4] == b"MUT";
                if !ok || !self.peer_takes_chat() || !self.remote.links.contains(&peer) || self.chat_inbox.len() >= 64 {
                    self.stats.chat_dropped += 1;
                    return;
                }
                self.stats.chat_received += 1;
                self.chat_inbox.push_back(b[1..].to_vec());
            }
            MSG_OUR_FORMS => {
                // a running match has read its own: this is for the next
                if let Some(m) = FormsMsg::decode(b).filter(|m| m.port == self.remote.port && self.remote.links.contains(&peer)) {
                    self.forms[1] = Some(m);
                }
            }
            MSG_OUR_SKINS => {
                // The running match already froze its presentation. A Workshop packet on this link can be held
                // alongside a peer's early lock-in for the next game.
                match SkinsMsg::decode(b) {
                    Some(mut m) if m.port == self.remote.port && self.remote.links.contains(&peer) && self.peer_is_ours(FEAT_SKINS) && our_features() & FEAT_SKINS != 0 => {
                        if !self.workshop_peer() {
                            m.fx = None;
                        }
                        if !self.props_peer() {
                            m.props = None;
                        }
                        if self.skins_closed {
                            if self.in_game && self.remote.active == Some(peer) {
                                self.next_workshop = (m.fx.is_some() || m.props.is_some()).then_some(m);
                            }
                            return;
                        }
                        self.next_workshop = None;
                        if self.peer_skins.as_ref() != Some(&m) {
                            let shows = if m.skin.is_some() { "a Nucleus skin" } else if m.mix != [0; 5] { "a mix" } else { "a retail costume" };
                            eprintln!("slippi: the peer's skin message: port {} shows {shows}", m.port + 1);
                        }
                        self.peer_skins = Some(m);
                    }
                    _ => {}
                }
            }
            MSG_OUR_HELLO => {
                // a session note only; a garbled one, or one from another port, is ignored like an unknown id
                if let Some(h) = OurHello::decode(b).filter(|h| h.port == self.remote.port) {
                    if self.remote.hello.as_ref() != Some(&h) {
                        eprintln!("slippi: the peer runs our build ({})", h.describe());
                        self.remote.hello = Some(h);
                    }
                }
            }
            _ => {} // CONN_SELECTED, game-prep steps, suggestions, drops, unknown ids: not used in a direct 1v1
        }
    }

    /// `Disconnect`: tell the peer (with the reason word) on every link.
    pub fn disconnect(&mut self, reason: u32) {
        for l in self.remote.links.clone() {
            self.host.disconnect(l, reason);
        }
        self.host.flush();
        self.status = Status::Disconnected;
    }
}

/// The 8 game pad bytes (`SLIPPI_PAD_INPUT_SIZE`) of an input: buttons u16 BE, stick x/y, c-stick x/y, L, R.
pub fn pad_bytes(i: &crate::pad::RbInput) -> [u8; 8] {
    [(i.buttons >> 8) as u8, i.buttons as u8, i.raw[0] as u8, i.raw[1] as u8, i.raw[2] as u8, i.raw[3] as u8, i.pad_l, i.pad_r]
}

/// A received pad as a session input (present, confirmed, raw controller).
pub fn pad_input(b: &[u8]) -> crate::pad::RbInput {
    crate::pad::RbInput {
        present: 1,
        is_raw: 1,
        confirmed: 1,
        buttons: ((b[0] as u32) << 8) | b[1] as u32,
        raw: [b[2] as i8, b[3] as i8, b[4] as i8, b[5] as i8],
        pad_l: b[6],
        pad_r: b[7],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_build_parse() {
        // full: retail-less mod, early inputs + pings + static, a shield colour
        let mut p = vec![0xE0, b'M', b'U', b'B', 1, 1, 1, 4];
        p.extend_from_slice(b"abcd");
        p.push(3);
        p.extend_from_slice(b"Mod");
        p.extend_from_slice(&[7, 1, 0x11, 0x22, 0x33]);
        let b = PeerBuild::parse(&p).unwrap();
        assert!(b.mod_view && b.static_engine() && !b.truncated);
        assert_eq!((b.name.as_str(), b.fingerprint.as_str(), b.caps, b.shield), ("Mod", "abcd", Some(7), Some(0x112233)));
        assert_eq!(b.describe(), "Melee Unlocked build: Static Recomp; mod Mod abcd; capabilities early inputs, answers pre-match pings, static engine");
        // an older build: stops after the name, retail
        let b = PeerBuild::parse(&[0xE0, b'M', b'U', b'B', 1, 0, 0, 0, 0]).unwrap();
        assert_eq!(b.describe(), "Melee Unlocked build: Source Port; retail; capabilities unknown (older build)");
        // truncated mid fingerprint, and right after the tag
        let b = PeerBuild::parse(&[0xE0, b'M', b'U', b'B', 1, 0, 1, 9, b'a']).unwrap();
        assert!(b.truncated && b.describe().contains("truncated"));
        assert!(PeerBuild::parse(&[0xE0, b'M', b'U', b'B']).unwrap().truncated);
        // an unknown version is noted, not read
        assert!(PeerBuild::parse(&[0xE0, b'M', b'U', b'B', 9, 1, 2]).unwrap().describe().contains("unknown message version 9"));
        // garbage: not a build message
        assert!(PeerBuild::parse(&[]).is_none());
        assert!(PeerBuild::parse(&[0xE0]).is_none());
        assert!(PeerBuild::parse(&[0xE0, 1, 2, 3, 4, 5]).is_none());
        assert!(PeerBuild::parse(&[0x80, b'M', b'U', b'B', 1]).is_none());
        // control bytes in a name are masked
        let b = PeerBuild::parse(&[0xE0, b'M', b'U', b'B', 1, 0, 1, 0, 2, 0x1b, b'x', 0]).unwrap();
        assert_eq!(b.name, "?x");
    }

    #[test]
    fn our_hello_codec() {
        // v1 layout, round trip
        let b = OurHello::encode(1, FEAT_STRIKES | FEAT_HOVER_MIRROR);
        assert_eq!(b, vec![0xDE, b'G', b'D', b'M', b'H', 1, 1, 0, 0, 0, 5]);
        let h = OurHello::decode(&b).unwrap();
        assert_eq!((h.version, h.port, h.features), (1, 1, 5));
        assert!(h.has(FEAT_STRIKES) && h.has(FEAT_HOVER_MIRROR) && !h.has(FEAT_DECLARE) && h.has(0));
        assert_eq!(h.describe(), "protocol v1, features strikes, hover mirror");
        assert_eq!(OurHello::decode(&OurHello::encode(0, 0)).unwrap().describe(), "protocol v1, features none");
        assert_eq!(OurHello::decode(&OurHello::encode(0, OUR_FEATURES)).unwrap().describe(), "protocol v1, features strikes, declare, skins, workshop, props, forms");
        // a later version with unknown bits and appended fields: the prefix is read, the rest skipped
        let h = OurHello::decode(&[0xDE, b'G', b'D', b'M', b'H', 7, 0, 0x80, 0, 0x04, 0x02, 9, 9, 9]).unwrap();
        assert_eq!((h.version, h.port, h.features), (7, 0, 0x8000_0402));
        assert!(h.has(FEAT_DECLARE) && !h.has(FEAT_STRIKES));
        assert_eq!(h.describe(), "protocol v7, features declare, bit 10, bit 31");
        // truncated anywhere before the end of the v1 prefix, a bad tag, version 0, another id: not a hello
        for n in 0..b.len() {
            assert!(OurHello::decode(&b[..n]).is_none(), "{n}");
        }
        assert!(OurHello::decode(&[0xDE, b'G', b'D', b'M', b'X', 1, 1, 0, 0, 0, 0]).is_none());
        assert!(OurHello::decode(&[0xDE, b'G', b'D', b'M', b'H', 0, 1, 0, 0, 0, 0]).is_none());
        assert!(OurHello::decode(&[0xE0, b'G', b'D', b'M', b'H', 1, 1, 0, 0, 0, 0]).is_none());
        assert!(OurHello::decode(&[0xDE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]).is_none());
    }

    #[test]
    fn our_hello_id_is_free() {
        // stock Slippi Dolphin (Ishiiruka + mainline NetPlayProto.h, Ranked included) and Melee Unlocked ids
        let taken = [
            0x10, 0x11, 0x30, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x5F, 0x60, 0x61, 0x62, 0x63, 0x64, 0x70, 0x71, 0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x90, 0x91,
            0x92, 0x93, 0x94, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xB0, 0xB1, 0xC0, 0xC1, 0xC2, 0xC3, 0xC4, 0xD0, 0xD1, 0xE0, 0xE1, 0xE2, 0xF0, 0xF1, 0xF2,
        ];
        assert!(!taken.contains(&MSG_OUR_HELLO));
        assert!(!taken.contains(&MSG_OUR_SKINS));
        assert_ne!(MSG_OUR_HELLO, MSG_MU_CHAT);
        assert!(![MSG_OUR_HELLO, MSG_MU_CHAT, crate::voice::MSG_MU_VOICE, MSG_MU_BUILD, MSG_MU_EARLY_PAD].contains(&MSG_OUR_SKINS));
    }

    #[test]
    fn our_hello_receive() {
        let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        assert!(!c.peer_is_ours(0) && c.peer_hello().is_none());
        // unknown ids, garbled hellos and a hello from another port change nothing and make no note
        for p in [vec![0xDD, 1, 2, 3], vec![0xEF], vec![0xDE], vec![0xDE, b'G', b'D', b'M', b'H', 1], OurHello::encode(3, 0), vec![0xE1, 0, 0, 0, 1, 1]] {
            c.on_data(0, &p);
        }
        assert!(!c.peer_is_ours(0) && c.next_note().is_none());
        assert_eq!(c.status, Status::Initiated);
        c.on_data(0, &OurHello::encode(1, FEAT_DECLARE | 1 << 20));
        assert!(c.peer_is_ours(0) && c.peer_is_ours(FEAT_DECLARE) && !c.peer_is_ours(FEAT_STRIKES) && !c.peer_is_ours(FEAT_DECLARE | FEAT_STRIKES));
        assert_eq!(c.peer_hello().unwrap().version, 1);
        assert!(c.next_note().is_none());
        // the hand-off carries it
        let c2 = Client::import(Box::new(Null), &c.export()).unwrap();
        assert!(c2.peer_is_ours(FEAT_DECLARE) && !c2.hello_sent);
    }

    /// Melee Unlocked's reader (`slippi_net.cpp` NP_MSG_MU_BUILD, 1.0.64) over our build reply with chat, field by field.
    #[test]
    fn our_build_reply_with_chat_as_melee_unlocked_reads_it() {
        let b = mu_build_reply(1, false, true, false);
        assert_eq!(b, vec![0xE0, b'M', b'U', b'B', 1, 1, 0, 0, 0, 0, 0, 0x01, 0, 0, 0, 0x40]);
        let mut r = PacketR::new(&b[1..]);
        assert_eq!((r.u8(), r.u8(), r.u8(), r.u8()), (Some(b'M'), Some(b'U'), Some(b'B'), Some(1)));
        assert_eq!(r.u8(), Some(1)); // port
        assert_eq!(r.u8(), Some(0)); // mod_view: retail
        assert_eq!(r.u8(), Some(0)); // fingerprint length
        assert_eq!(r.u8(), Some(0)); // name length
        let caps = r.u8().unwrap();
        assert_eq!(caps & 0x0F, 0); // no early inputs, no pings, not Static, no rules digest
        assert_eq!(r.u8(), Some(0)); // no shield colour
        let caps2 = r.u8().unwrap();
        assert_ne!(caps2, 0, "a zero second byte stops the reader before caps4");
        assert_eq!(caps2, 0x01);
        assert_eq!(r.u8(), Some(0)); // caps3: no squad, previews, setup hash, warm-up, pause rule, free-for-all
        assert_eq!((r.u8(), r.u8()), (Some(0), Some(0))); // port colours: none
        assert_eq!(r.u8(), Some(0x40)); // caps4: chat only
        assert_eq!(r.u8(), None); // no caps5
        let pb = PeerBuild::parse(&b).unwrap();
        assert!(pb.takes_chat() && !pb.static_engine() && !pb.truncated);
        assert!(!PeerBuild::parse(&mu_build_reply(1, true, false, false)).unwrap().takes_chat());
        // with early inputs too: capability bit 0 and chat, the rest as above
        let e = mu_build_reply(1, true, true, false);
        assert_eq!(e, vec![0xE0, b'M', b'U', b'B', 1, 1, 0, 0, 0, 0x01, 0, 0x01, 0, 0, 0, 0x40]);
        let pe = PeerBuild::parse(&e).unwrap();
        assert!(pe.takes_chat() && pe.caps == Some(1));
    }

    /// A Melee Unlocked 1.0.64 build message (its full layout: digest, shield, caps2..caps5) is read through to caps4.
    #[test]
    fn hero_build_message_chat_bit() {
        let mut p = vec![0xE0, b'M', b'U', b'B', 1, 0, 0, 0, 0];
        p.push(0x0A | 0x10 | 0x40); // caps: pings, ranked digest, upstream bits
        p.extend(std::iter::repeat_n(b'd', 64));
        p.extend_from_slice(&[1, 0x11, 0x22, 0x33]); // shield
        p.extend_from_slice(&[0x7F, 0xFC, 2, 0, 0x40 | 0x08 | 0x20 | 0x80, 0x07]); // caps2, caps3, colours, caps4, caps5
        let pb = PeerBuild::parse(&p).unwrap();
        assert_eq!(pb.shield, Some(0x112233));
        assert_eq!((pb.caps2, pb.caps3, pb.colours, pb.caps4, pb.caps5), (Some(0x7F), Some(0xFC), Some([2, 0]), Some(0xE8), Some(7)));
        assert!(pb.takes_chat());
        // without the chat bit, or an older build stopping at the colours: no chat
        let mut q = p.clone();
        q[p.len() - 2] = 0x08;
        assert!(!PeerBuild::parse(&q).unwrap().takes_chat());
        assert!(!PeerBuild::parse(&p[..p.len() - 2]).unwrap().takes_chat());
        // a zero second byte: the reader stops there
        let mut z = p.clone();
        z[p.len() - 6] = 0;
        assert!(!PeerBuild::parse(&z).unwrap().takes_chat());
    }

    fn skins_client() -> (Client, usize) {
        let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        let l = c.host.connect(Addr::new(0x7F00_0001, 2), 3, 0).unwrap();
        c.host.peers[l].state = PeerState::Connected;
        c.remote.links.push(l);
        c.remote.active = Some(l);
        c.status = Status::Connected;
        (c, l)
    }
    fn skins_msg(port: u8, n: u8, partner: bool) -> SkinsMsg {
        SkinsMsg {
            version: 1,
            port,
            character: 14,
            colour: 2,
            skin: Some(SkinWireId { nucleus_mod: 12816, nucleus_file: 7000 + n as u32, sha256: [n; 32], partner: partner.then_some((8000, [n ^ 0xFF; 32])) }),
            mix: [0; 5],
            fx: None,
            props: None,
        }
    }

    #[test]
    fn skins_msg_roundtrip_and_prefix_tolerant() {
        for m in [skins_msg(1, 3, false), skins_msg(0, 4, true), SkinsMsg { version: 1, port: 2, character: 0, colour: 0, skin: None, mix: [0; 5], fx: None, props: None }] {
            let b = m.encode();
            assert_eq!(b[0], MSG_OUR_SKINS);
            assert_eq!(SkinsMsg::decode(&b), Some(m.clone()));
            // a later version appends: the prefix still reads
            let mut v2 = b.clone();
            v2[5] = 2;
            v2.extend_from_slice(&[9, 9, 9]);
            assert_eq!(SkinsMsg::decode(&v2).map(|x| (x.port, x.skin)), Some((m.port, m.skin)));
        }
        // the exact layout of a skin with a partner (A1): id tag v port char colour has mod file sha has_p pfile psha
        let b = skins_msg(1, 3, true).encode();
        assert_eq!(b.len(), 1 + 4 + 4 + 1 + 4 + 4 + 32 + 1 + 4 + 32);
        assert_eq!(&b[..10], &[0xDF, b'G', b'D', b'M', b'S', 1, 1, 14, 2, 1]);
        assert_eq!(&b[10..18], &[0, 0, 0x32, 0x10, 0, 0, 0x1B, 0x5B]);
        // malformed: short, a bad flag, version 0
        assert_eq!(SkinsMsg::decode(&b[..20]), None);
        let mut bad = b.clone();
        bad[9] = 7;
        assert_eq!(SkinsMsg::decode(&bad), None);
        let mut v0 = b.clone();
        v0[5] = 0;
        assert_eq!(SkinsMsg::decode(&v0), None);
    }

    #[test]
    fn a_mix_goes_behind_the_skins_message() {
        for skin in [None, skins_msg(1, 3, true).skin] {
            let plain = SkinsMsg { skin, ..skins_msg(1, 3, true) };
            let m = SkinsMsg { mix: [17732, 0, 0, 0xFFFF_FFFF, 0], ..plain.clone() };
            let b = m.encode();
            assert_eq!(SkinsMsg::decode(&b), Some(m));
            // an older version reads the part before it, which is the whole message without a mix
            let known = plain.encode().len();
            assert_eq!((&b[..known], b.len()), (&plain.encode()[..], known + 20));
            for n in known..b.len() {
                assert_eq!(SkinsMsg::decode(&b[..n]), Some(plain.clone()), "cut off at {n}");
            }
        }
    }

    #[test]
    fn foreign_port_or_bad_tag_ignored() {
        let (mut c, l) = skins_client();
        c.on_data(l, &OurHello::encode(1, FEAT_SKINS));
        // another port, a bad tag, a stranger link
        c.on_data(l, &skins_msg(3, 1, false).encode());
        let mut tag = skins_msg(1, 1, false).encode();
        tag[2] = b'X';
        c.on_data(l, &tag);
        c.on_data(l + 7, &skins_msg(1, 1, false).encode());
        assert_eq!(c.peer_skins(), None);
        assert_eq!(c.status, Status::Connected);
        c.on_data(l, &skins_msg(1, 1, false).encode());
        assert_eq!(c.peer_skins(), Some(skins_msg(1, 1, false)));
    }

    #[test]
    fn stock_peer_never_gets_0xdf() {
        let (mut c, l) = skins_client();
        let before = c.host.backlog(l);
        // no hello (stock Slippi Dolphin), or Melee Unlocked's build message: held back, and theirs is not read
        assert!(!c.send_our_skins(&skins_msg(0, 1, false)));
        c.on_data(l, &mu_build_reply(1, true, true, false));
        let before = before + 1; // our build reply to theirs
        assert!(!c.send_our_skins(&skins_msg(0, 1, false)));
        c.on_data(l, &skins_msg(1, 1, false).encode());
        assert_eq!(c.peer_skins(), None);
        assert_eq!(c.host.backlog(l), before, "no 0xDF was queued for a peer without the hello bit");
        // our build without the skins bit (an older one): held back too
        c.on_data(l, &OurHello::encode(1, FEAT_STRIKES));
        assert!(!c.send_our_skins(&skins_msg(0, 1, false)));
        // with the bit: sent
        c.on_data(l, &OurHello::encode(1, FEAT_SKINS | FEAT_STRIKES));
        assert!(c.send_our_skins(&skins_msg(0, 1, false)));
        assert_eq!(c.host.backlog(l), before + 1);
    }

    #[test]
    fn late_and_duplicate_skin_messages() {
        let (mut c, l) = skins_client();
        c.on_data(l, &OurHello::encode(1, FEAT_SKINS));
        // twice, then a change: the latest before the launch wins
        c.on_data(l, &skins_msg(1, 1, false).encode());
        c.on_data(l, &skins_msg(1, 1, false).encode());
        c.on_data(l, &skins_msg(1, 2, true).encode());
        assert_eq!(c.peer_skins(), Some(skins_msg(1, 2, true)));
        // the match launches: a late one is ignored, and nothing goes out
        c.start_game();
        c.on_data(l, &skins_msg(1, 3, false).encode());
        assert_eq!(c.peer_skins(), Some(skins_msg(1, 2, true)));
        assert!(!c.send_our_skins(&skins_msg(0, 1, false)));
        // carried over a link hand-off
        let c2 = Client::import(Box::new(Null), &c.export()).unwrap();
        assert_eq!(c2.peer_skins(), Some(skins_msg(1, 2, true)));
        // the next game's select: a fresh exchange
        c.end_game();
        assert_eq!(c.peer_skins(), None);
        c.on_data(l, &skins_msg(1, 4, false).encode());
        assert_eq!(c.peer_skins(), Some(skins_msg(1, 4, false)));
    }

    #[test]
    fn v3_props_roundtrip_truncation_and_export_handoff() {
        let recipe = "PROP1;1|crown|s:head|0.000,0.100,0.000|0.00,0.00,0.00|1.000,1.000,1.000|ffffffff|1".to_string();
        for fx in [None, Some("1:2:-,-,-,-,-,-,-:,,,,".to_string())] {
            let m = SkinsMsg {
                version: 3,
                port: 1,
                character: 20,
                colour: 0,
                skin: None,
                mix: [12, 0, 0, 0, 0],
                fx: fx.clone(),
                props: Some(recipe.clone()),
            };
            let wire = m.encode();
            assert_eq!(SkinsMsg::decode(&wire), Some(m.clone()));
            // Truncating inside the props payload still preserves skin, mix, and fx!
            let cut = SkinsMsg::decode(&wire[..wire.len() - 3]).unwrap();
            assert_eq!(cut.mix, [12, 0, 0, 0, 0]);
            assert_eq!(cut.fx, fx);
            assert_eq!(cut.props, None);
        }

        // Link handoff preserves both peer props and local own_props, and legacy peers strip props cleanly.
        let (mut c, l) = skins_client();
        c.on_data(l, &OurHello::encode(1, FEAT_SKINS | FEAT_WORKSHOP | FEAT_PROPS));
        let ours = SkinsMsg { props: Some(recipe.clone()), ..skins_msg(0, 1, false) };
        assert!(c.send_our_skins(&ours));
        let theirs = SkinsMsg { version: 3, props: Some(recipe.clone()), ..skins_msg(1, 2, false) };
        c.on_data(l, &theirs.encode());
        assert_eq!(c.peer_skins().and_then(|m| m.props), Some(recipe.clone()));
        let c2 = Client::import(Box::new(Null), &c.export()).unwrap();
        assert_eq!(c2.own_props(), Some(recipe.as_str()));
        assert_eq!(c2.peer_skins().and_then(|m| m.props), Some(recipe));
    }

    /// Nothing goes to a peer that never announced chat, and nothing from it is read.
    #[test]
    fn chat_gated_on_the_caps_bit() {
        let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        let l = c.host.connect(Addr::new(0x7F00_0001, 2), 3, 0).unwrap();
        c.host.peers[l].state = PeerState::Connected;
        c.remote.links.push(l);
        c.remote.active = Some(l);
        c.status = Status::Connected;
        let line = crate::chat_wire::encode(&crate::chat_wire::Message { text: "gg".into(), ..Default::default() });
        let mut wire = vec![MSG_MU_CHAT];
        wire.extend_from_slice(&line);
        // no build message at all (stock Slippi Dolphin)
        let before = c.host.backlog(l);
        assert!(!c.send_mu_chat(&line));
        c.on_data(l, &wire);
        assert!(c.take_mu_chat().is_none());
        // a build message without the bit (Melee Unlocked with chat off, or a build before chat)
        c.on_data(l, &mu_build_reply(1, true, false, false));
        let before = before + 1; // our build reply answers it (it announces our chat); no chat line goes out
        assert!(!c.peer_takes_chat() && !c.send_mu_chat(&line));
        c.on_data(l, &wire);
        assert!(c.take_mu_chat().is_none());
        assert_eq!(c.host.backlog(l), before, "nothing was queued for the peer");
        assert_eq!((c.stats.chat_withheld, c.stats.chat_dropped, c.stats.chat_sent), (2, 2, 0));
        // the bit: both ways
        c.on_data(l, &mu_build_reply(1, false, true, false));
        assert!(c.peer_takes_chat() && c.send_mu_chat(&line));
        assert_eq!(c.host.backlog(l), before + 1);
        c.on_data(l, &wire);
        assert_eq!(c.take_mu_chat(), Some(line.clone()));
        // malformed: too short, wrong tag
        c.on_data(l, &[MSG_MU_CHAT, b'M', b'U', b'T']);
        c.on_data(l, &[&[MSG_MU_CHAT, b'X'][..], &line[1..]].concat());
        assert!(c.take_mu_chat().is_none());
        // a line not taken yet goes over the hand-off
        c.on_data(l, &wire);
        let mut c2 = Client::import(Box::new(Null), &c.export()).unwrap();
        assert!(c2.peer_takes_chat());
        assert_eq!(c2.take_mu_chat(), Some(line));
        // between two of our builds the hello's chat bit stands for caps4
        let mut d = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        assert!(!d.peer_takes_chat());
        d.on_data(0, &OurHello::encode(1, FEAT_CHAT));
        assert!(d.peer_takes_chat());
        let mut e = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        e.on_data(0, &OurHello::encode(1, FEAT_STRIKES));
        assert!(!e.peer_takes_chat());
    }

    #[test]
    fn early_pad_wire_is_melee_unlocked_s() {
        // NetplayClient::SendEarlyPad: id, 'M' 'U' 'E', version 1, player_idx_, target (sf::Packet: big-endian), 8 bytes
        let b = encode_early_pad(1, 0x0102_0304, &[0x11, 0x22, 0x80, 0x7F, 3, 0xFD, 43, 200]);
        assert_eq!(b, vec![0xE1, b'M', b'U', b'E', 1, 1, 1, 2, 3, 4, 0x11, 0x22, 0x80, 0x7F, 3, 0xFD, 43, 200]);
        assert_eq!(b.len(), MU_EARLY_PAD_LEN);
        assert_eq!(decode_early_pad(&b), Some((1, 0x0102_0304, [0x11, 0x22, 0x80, 0x7F, 3, 0xFD, 43, 200])));
        assert_eq!(decode_early_pad(&encode_early_pad(0, -3, &[0; 8])).unwrap().1, -3);
        // what Melee Unlocked drops: another version or tag, a short message
        let mut v = b.clone();
        v[4] = 2;
        assert!(decode_early_pad(&v).is_none());
        let mut t = b.clone();
        t[3] = b'X';
        assert!(decode_early_pad(&t).is_none());
        assert!(decode_early_pad(&b[..b.len() - 1]).is_none());
    }

    /// Melee Unlocked's NP_MSG_MU_BUILD reader (slippi_net.cpp, 1.0.64), as far as early inputs go: returns
    /// (early pads, pings, static engine, rules digest, caps2) the way it reads them, or None for "invalid".
    fn mu_reads_build(b: &[u8]) -> Option<(bool, bool, bool, bool, u8)> {
        let mut r = PacketR::new(b);
        if r.u8()? != 0xE0 {
            return None;
        }
        let (m, u, bb, version, _port, _mod_view, fp_len) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?);
        if m != b'M' || u != b'U' || bb != b'B' || version != 1 {
            return None;
        }
        for _ in 0..fp_len {
            if r.u8().is_none() {
                break;
            }
        }
        if let Some(n) = r.u8() {
            for _ in 0..n {
                if r.u8().is_none() {
                    break;
                }
            }
        }
        let caps = r.u8().unwrap_or(0);
        if caps & 8 != 0 {
            for _ in 0..64 {
                r.u8();
            }
        }
        if r.u8() == Some(1) {
            r.u8();
            r.u8();
            r.u8();
        }
        let caps2 = r.u8().unwrap_or(0);
        // without caps2 the upstream bits are masked off; bit 0 (early) and bits 1-3 keep their meaning
        Some((caps & 1 != 0, caps & 2 != 0, caps & 4 != 0, caps & 8 != 0, caps2))
    }

    #[test]
    fn our_build_reply_reads_as_early_inputs_only() {
        let b = mu_build_reply(1, true, false, false);
        assert_eq!(mu_reads_build(&b), Some((true, false, false, false, 0)), "early pads, nothing else");
        let pb = PeerBuild::parse(&b).unwrap();
        assert_eq!((pb.port, pb.caps, pb.mod_view, pb.truncated), (Some(1), Some(1), false, false));
        assert!(!pb.takes_chat());
    }

    #[test]
    fn early_inputs_with_a_melee_unlocked_peer() {
        // a Melee Unlocked Source Port (port 1) announcing early inputs + pings, then shield none, caps2..caps5, as 1.0.64
        // lays its message out; the loop is this side's setting on, then off
        let mu = vec![MSG_MU_BUILD, b'M', b'U', b'B', 1, 1, 0, 0, 0, 0x03, 0, 0x0F, 0x0D, 0, 0, 0, 0];
        for on in [true, false] {
            let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
            c.early_local = on;
            let l = c.host.connect(Addr::new(0x7F00_0001, 2), 3, 0).unwrap();
            c.host.peers[l].state = PeerState::Connected;
            c.remote.links.push(l);
            c.remote.active = Some(l);
            c.status = Status::Connected;
            // before its build message: its early pads are dropped, and nothing is sent its way
            c.on_data(l, &encode_early_pad(1, 10, &[1; 8]));
            assert_eq!((c.early_received, c.early_dropped), (0, 1));
            assert!(!c.peer_takes_early());
            let before = c.host.backlog(l);
            c.on_data(l, &mu);
            assert!(c.peer_takes_early());
            // the reply (our build message) goes out once, with early inputs or chat on here
            let replies = (on || chat_offered()) as usize;
            assert_eq!(c.host.backlog(l), before + replies);
            c.on_data(l, &mu);
            assert_eq!(c.host.backlog(l), before + replies, "once per link");
            assert_eq!(c.early_both(), on);
            c.on_data(l, &encode_early_pad(1, 11, &[2; 8]));
            c.on_data(l, &encode_early_pad(0, 12, &[3; 8])); // our own port: not the peer's pad
            assert_eq!(c.early_received, on as u64);
            assert_eq!(c.take_early_pads().collect::<Vec<_>>(), if on { vec![(1, 11, [2; 8])] } else { vec![] });
        }
        // a peer that runs our build never gets a build message: its hello says early inputs instead
        let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        c.early_local = true;
        c.on_data(0, &OurHello::encode(1, FEAT_EARLY_INPUTS));
        assert!(c.early_both());
        // the hand-off carries this side's setting and the reply state
        let c2 = Client::import(Box::new(Null), &c.export()).unwrap();
        assert!(c2.early_local && c2.early_both());
    }

    #[test]
    fn our_hello_resent_on_link_switch() {
        // two live links, the hello out on the first; that link going down before the match sends it again on the other
        let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        for _ in 0..2 {
            let l = c.host.connect(Addr::new(0x7F00_0001, 2), 3, 0).unwrap();
            c.host.peers[l].state = PeerState::Connected;
            c.remote.links.push(l);
        }
        let (a, b) = (c.remote.links[0], c.remote.links[1]);
        c.status = Status::Connected;
        c.remote.active = Some(a);
        c.send_hello();
        assert!(c.hello_sent);
        let before = c.host.backlog(b);
        c.on_disconnect(a, 0);
        assert_eq!(c.remote.active, Some(b));
        assert_eq!(c.status, Status::Connected);
        assert!(c.hello_sent && c.host.backlog(b) == before + 1);
        // in a match the link going down ends the session instead: nothing is sent
        c.in_game = true;
        let before = c.host.backlog(b);
        c.on_disconnect(b, 0);
        assert_eq!(c.remote.active, None);
        assert_eq!(c.host.backlog(b), before);
    }

    #[test]
    fn selections_layout() {
        let s = Selections { character_id: 2, character_color: 1, is_character_selected: true, player_idx: 1, stage_id: 0x20, is_stage_selected: true, rng_offset: 0x1234, team_id: 0, alt_stage_mode: 0 };
        let b = s.encode();
        assert_eq!(b, vec![0x82, 2, 1, 1, 1, 0, 0x20, 1, 0, 0, 0x12, 0x34, 0, 0]);
        let mut r = PacketR::new(&b);
        r.o = 1;
        assert_eq!(Selections::decode(&mut r), Some(s));
    }

    #[test]
    fn synced_state_layout() {
        let mut state = melee_core::slippi_online::SyncedState { seconds: 0x0000_0123, ..Default::default() };
        // percent under 999 (SYNCED_STATE decode clamps since 450aa2097; 0x0A0B came back as 999)
        state.fighters[1] = melee_core::slippi_online::SyncedFighter { stocks: 2, percent: 0x030B };
        let m = SyncedMsg { port: 1, match_id: "ab".into(), game_idx: 2, tiebreak_idx: 0, state };
        let b = m.encode();
        // id, port, string (u32 len + bytes), game, tiebreak, seconds, 4 x (u8, u16)
        assert_eq!(&b[..12], &[0x86, 1, 0, 0, 0, 2, b'a', b'b', 0, 0, 0, 2]);
        assert_eq!(b.len(), 1 + 1 + 6 + 4 + 4 + 4 + 12);
        assert_eq!(&b[b.len() - 9..b.len() - 6], &[2, 0x03, 0x0B]);
        assert_eq!(SyncedMsg::decode(&b), Some(m));
    }

    #[test]
    fn pad_layout() {
        let m = PadMsg { frame: 5, port: 0, checksum_frame: 3, checksum: 0xAABBCCDD, pads: vec![[1; 9], [2; 9]] };
        let b = m.encode();
        assert_eq!(&b[..PAD_HEADER], &[0x80, 0, 0, 0, 5, 0, 0, 0, 0, 3, 0xAA, 0xBB, 0xCC, 0xDD]);
        assert_eq!(b.len(), PAD_HEADER + 18);
        assert_eq!(PadMsg::decode(&b), Some(m));
        assert_eq!(encode_ack(7, 1), vec![0x81, 0, 0, 0, 7, 1]);
    }

    struct Null;
    impl Transport for Null {
        fn send(&mut self, _: &Addr, d: &[u8]) -> i32 {
            d.len() as i32
        }
        fn recv(&mut self, _: &mut Addr, _: &mut [u8]) -> i32 {
            0
        }
    }

    #[test]
    fn bad_selections_disconnect() {
        let good = Selections { character_id: 9, character_color: 2, is_character_selected: true, player_idx: 1, stage_id: 0x1F, is_stage_selected: true, rng_offset: 1, team_id: 0, alt_stage_mode: 0 };
        let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
        c.accept_selections(good);
        assert_eq!(c.next_note(), Some(Note::Selections(good)));
        for bad in [Selections { character_id: 200, ..good }, Selections { character_color: 9, ..good }, Selections { stage_id: 0x40, ..good }] {
            let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
            c.status = Status::Connected;
            c.accept_selections(bad);
            assert_eq!(c.status, Status::Disconnected);
            assert_eq!(c.next_note(), Some(Note::Disconnected { reason: REASON_BAD_SELECTIONS }));
            assert!(c.remote.selections.is_none());
        }
    }

    /// Voice (crate::voice): nothing is announced, sent or taken on a link that does not offer it (every Slippi link);
    /// on an offered link only once the peer's build carried the voice bit; the offer survives the link hand-off.
    #[test]
    fn voice_gated_on_offer_and_caps_bit() {
        static GOT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        crate::voice::set_sink(|_, _, _, _| {
            GOT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let up = |offer: bool| {
            let mut c = Client::new(Box::new(Null), 0, Addr::new(0x7F00_0001, 2), 1);
            c.set_voice_offer(offer);
            let l = c.remote.links[0];
            c.host.peers[l].state = PeerState::Connected;
            c.on_connect(l);
            (c, l)
        };
        let frame = |port: u8| {
            let mut m = vec![crate::voice::MSG_MU_VOICE];
            m.extend_from_slice(&crate::voice::wire::encode(port, 5, 0, &[0xF8, 1, 2]).unwrap());
            m
        };
        // a Slippi link: a voiced peer's frames are not taken, and a Melee Unlocked build message gets no voice back
        let (mut c, l) = up(false);
        let mu_voice = crate::voice::build_message(1, crate::voice::CAPS4_VOICE);
        c.on_data(l, &mu_voice);
        assert!(!c.voice_on());
        let before = GOT.load(std::sync::atomic::Ordering::SeqCst);
        c.on_data(l, &frame(1));
        assert_eq!(GOT.load(std::sync::atomic::Ordering::SeqCst), before);
        assert_eq!((c.stats.voice_received, c.stats.voice_dropped), (0, 1));
        // offered, a Melee Unlocked peer: its build message (voice bit) is answered with ours (voice bit), once
        let (mut c, l) = up(true);
        let plain = c.host.backlog(l);
        assert!(!c.voice_on(), "not before the peer said voice");
        c.on_data(l, &frame(1));
        assert_eq!(c.stats.voice_dropped, 1);
        c.on_data(l, &crate::voice::build_message(1, 0));
        assert!(!c.voice_on(), "the peer has voice off");
        assert_eq!(c.host.backlog(l), plain + 1, "our build message answers theirs");
        c.on_data(l, &mu_voice);
        assert_eq!(c.host.backlog(l), plain + 1, "once per link");
        assert!(c.voice_on());
        c.on_data(l, &frame(1));
        assert_eq!(c.stats.voice_received, 1);
        // another port's frame, and Melee Unlocked's version 2 hello: not played
        c.on_data(l, &frame(0));
        c.on_data(l, &[crate::voice::MSG_MU_VOICE, b'M', b'U', b'V', 2, 1, 0, 0, crate::voice::wire::FLAG_HELLO, 0]);
        assert_eq!((c.stats.voice_received, c.stats.voice_dropped), (1, 3));
        // the hand-off keeps the offer
        let c2 = Client::import(Box::new(Null), &c.export()).unwrap();
        assert!(c2.voice_offered() && c2.voice_on());
        // our reply: voice::build_message's layout, the early bit in the capability byte only when early inputs are on
        let mut want = crate::voice::build_message(3, crate::voice::CAPS4_VOICE);
        assert_eq!(mu_build_reply(3, false, false, true), want);
        want[9] = MU_CAP_EARLY_INPUTS;
        assert_eq!(mu_build_reply(3, true, false, true), want);
        assert_eq!(crate::voice::caps4_of(&mu_build_reply(3, true, false, true)), Some(crate::voice::CAPS4_VOICE));
        assert_eq!(crate::voice::caps4_of(&mu_build_reply(3, true, false, false)), None);
        // chat and voice in one message: Melee Unlocked keeps only a peer's latest build message
        assert_eq!(crate::voice::caps4_of(&mu_build_reply(3, true, true, true)), Some(CAPS4_CHAT | crate::voice::CAPS4_VOICE));
        // two of our builds: the hello's voice bit, both ways; no build message between them
        let (mut c, l) = up(true);
        let plain = c.host.backlog(l);
        c.on_data(l, &OurHello::encode(1, FEAT_VOICE));
        assert!(c.voice_on());
        assert_eq!(c.host.backlog(l), plain, "no 0xE0 to our build");
        let (mut c, l) = up(true);
        c.on_data(l, &OurHello::encode(1, 0));
        assert!(!c.voice_on(), "our build with voice off");
        let (mut c, l) = up(false);
        c.on_data(l, &OurHello::encode(1, FEAT_VOICE));
        assert!(!c.voice_on(), "not offered here");
    }

    #[test]
    fn synced_state_is_clamped() {
        let mut state = melee_core::slippi_online::SyncedState { seconds: u32::MAX, ..Default::default() };
        state.fighters[0] = melee_core::slippi_online::SyncedFighter { stocks: 200, percent: 60000 };
        let m = SyncedMsg { port: 1, match_id: "x".into(), game_idx: 0, tiebreak_idx: 0, state };
        let d = SyncedMsg::decode(&m.encode()).unwrap().state;
        assert_eq!((d.seconds, d.fighters[0].stocks, d.fighters[0].percent), (480, 4, 999));
    }
}
