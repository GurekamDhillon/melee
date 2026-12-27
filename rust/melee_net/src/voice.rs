//! Proximity voice chat on a YouGame match's link: Melee Unlocked's `NP_MSG_MU_VOICE` (0xED), announced by
//! `MU_BUILD_CAPS4_VOICE` (0x02 in the build message's fourth capability byte).
//!
//! Ported from Hero's Melee Unlocked 1.0.64 (`port/runtime/host/voice_wire.h` and the voice parts of
//! `hle/slippi_net.cpp`, GPL-2.0-or-later, used under GPL-3.0-or-later with his permission): the message bytes are
//! his, byte for byte, so a Melee Unlocked peer and this build hear each other. The code is ours.
//!
//! What lives here is the network side only, with no audio and no codec: the wire ([`wire`]), the build message that
//! announces voice ([`build_message`]), and the bus between the match link and the voice engine (`melee_voice`, wired
//! up by the game binary): frames this player says go out through [`queue_outbound`] / [`take_outbound`], frames the
//! peer says come in through the sink set with [`set_sink`]. Nothing here touches game memory, pads, checksums or
//! replays: a voice frame is never part of the game.
//!
//! Who may talk (Hero's rule, kept): voice is offered only on a YouGame match's link and only while this player has
//! voice chat on ([`crate::slippi::Client::set_voice_offer`]); it runs only when the peer's build message carried the
//! voice bit too. A Slippi connection never offers it, so nothing is announced, sent or accepted there.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// `NP_MSG_MU_VOICE`: one 20 ms Opus frame, unreliable on the pads' channel (1).
pub const MSG_MU_VOICE: u8 = 0xED;
/// `MU_BUILD_CAPS4_VOICE`: this player has voice chat on and takes `NP_MSG_MU_VOICE`.
pub const CAPS4_VOICE: u8 = 0x02;
/// `MU_BUILD_CAPS2_FRIENDS_LOBBY`: the second capability byte must be non-zero for a Melee Unlocked reader to go on to
/// the third and fourth bytes (`has_caps3 = caps2 && ...`). The same byte and reason as the chat lane's build message
/// (merge point: one build message carries both bits).
pub const CAPS2_FRIENDS_LOBBY: u8 = 0x01;

/// The voice message's bytes after its id (Hero's `voice_wire.h`).
pub mod wire {
    /// 'M' 'U' 'V', version, sender's in-game port, sequence (big endian), flags.
    pub const HEADER: usize = 8;
    /// Opus's largest packet (version 2 frames may be this big).
    pub const MAX_OPUS: usize = 1275;
    /// A version 1 frame holds at most this many Opus bytes (102 kbps at 20 ms).
    pub const MAX_OPUS_V1: usize = 255;
    /// Flags bit 0: the last frame before the sender stopped talking.
    pub const FLAG_END: u8 = 1;
    /// Flags bit 1 (version 2 only): Melee Unlocked's "I take version 2" hello, one byte that is not played.
    pub const FLAG_HELLO: u8 = 2;
    /// The version this build sends (Hero's `kVersion`): every frame is version 1, at most [`MAX_OPUS_V1`] bytes.
    pub const VERSION: u8 = 1;
    /// Melee Unlocked 1.0.49 on (`kVersionBig`): read, never sent here (we never say the hello, so a Melee Unlocked
    /// peer keeps sending us version 1).
    pub const VERSION_BIG: u8 = 2;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Frame<'a> {
        pub version: u8,
        pub player: u8,
        pub sequence: u16,
        pub flags: u8,
        pub opus: &'a [u8],
    }

    /// The payload (after the id byte) of a version 1 frame; None when it cannot be sent (Hero's `encode` returning 0:
    /// an empty or oversized frame, a port past 3, a flag other than [`FLAG_END`]).
    pub fn encode(player: u8, sequence: u16, flags: u8, opus: &[u8]) -> Option<Vec<u8>> {
        if opus.is_empty() || opus.len() > MAX_OPUS_V1 || player > 3 || flags & !FLAG_END != 0 {
            return None;
        }
        let mut v = Vec::with_capacity(HEADER + opus.len());
        v.extend_from_slice(&[b'M', b'U', b'V', VERSION, player]);
        v.extend_from_slice(&sequence.to_be_bytes());
        v.push(flags);
        v.extend_from_slice(opus);
        Some(v)
    }

    /// Hero's `decode`: versions 1 and 2, his size and flag limits. `data` is the payload after the id byte.
    pub fn decode(data: &[u8]) -> Option<Frame<'_>> {
        if data.len() <= HEADER || data.len() > HEADER + MAX_OPUS {
            return None;
        }
        if &data[..3] != b"MUV" || (data[3] != VERSION && data[3] != VERSION_BIG) {
            return None;
        }
        let big = data[3] == VERSION_BIG;
        if !big && data.len() > HEADER + MAX_OPUS_V1 {
            return None;
        }
        let allowed = if big { FLAG_END | FLAG_HELLO } else { FLAG_END };
        if data[4] > 3 || data[7] & !allowed != 0 {
            return None;
        }
        Some(Frame { version: data[3], player: data[4], sequence: u16::from_be_bytes([data[5], data[6]]), flags: data[7], opus: &data[HEADER..] })
    }
}

/// Our `NP_MSG_MU_BUILD`, as a Melee Unlocked peer reads it (1.0.64 `slippi_net.cpp`): version 1, our port, the retail
/// game (no mod view, fingerprint or name), first capability byte 0 (no early inputs, no pre-match pings, the native
/// engine, no ranked digest; with the later bytes present, 0 also claims no arena rooms, L-cancel, Gecko or warm-up), no
/// shield colour, second byte [`CAPS2_FRIENDS_LOBBY`] only so the reader goes on, third byte 0, no port colours, then
/// `caps4` and nothing else (no fifth byte). The layout is the chat lane's `our_build_message` byte for byte, so the
/// two merge into one message whose fourth byte carries both bits (Melee Unlocked keeps only the latest build message
/// of a peer: two messages would each clear the other's bit).
pub fn build_message(port: u8, caps4: u8) -> Vec<u8> {
    vec![crate::slippi::MSG_MU_BUILD, b'M', b'U', b'B', 1, port, 0, 0, 0, 0, 0, CAPS2_FRIENDS_LOBBY, 0, 0, 0, caps4]
}

/// The fourth capability byte of a peer's build message (the whole packet, id included), in Melee Unlocked's reading
/// order: None when the message stops before it (an older build, or a zero second byte, after which the reader stops).
pub fn caps4_of(build: &[u8]) -> Option<u8> {
    let mut i = 0usize;
    let mut next = || {
        let v = build.get(i).copied();
        i += 1;
        v
    };
    if next()? != crate::slippi::MSG_MU_BUILD || next()? != b'M' || next()? != b'U' || next()? != b'B' || next()? != 1 {
        return None;
    }
    let _port = next()?;
    let _mod_view = next()?;
    let fp = next()? as usize;
    for _ in 0..fp {
        next()?;
    }
    let name = next()? as usize;
    for _ in 0..name {
        next()?;
    }
    let caps = next()?;
    if caps & 8 != 0 {
        for _ in 0..64 {
            next()?;
        }
    }
    if next()? == 1 {
        for _ in 0..3 {
            next()?;
        }
    }
    let caps2 = next()?;
    if caps2 == 0 {
        return None;
    }
    let _caps3 = next()?;
    let _c1 = next()?;
    let _c2 = next()?;
    next()
}

// ---- the bus (any thread) -----------------------------------------------------------------------------------------

/// A frame the peer said: port, sequence, flags, Opus bytes. Called on whatever thread polls the link (the online
/// select's session, the match loop): it must only queue (`melee_voice::receive` takes a short lock and copies).
pub type Sink = fn(player: u8, sequence: u16, flags: u8, opus: &[u8]);
static SINK: OnceLock<Sink> = OnceLock::new();

/// Where received voice frames go (the game binary sets it once at start). Without one they are dropped.
pub fn set_sink(f: Sink) {
    let _ = SINK.set(f);
    drop(out());
}

/// A received frame for the voice engine (from [`crate::slippi::Client`]).
pub(crate) fn deliver(player: u8, sequence: u16, flags: u8, opus: &[u8]) {
    if let Some(f) = SINK.get() {
        f(player, sequence, flags, opus);
    }
}

/// Outbound frames (the payload after the id byte), oldest first. Bounded: frames older than [`OUT_MAX`] are dropped
/// (a link nobody polls for a moment loses voice, never holds it). The static is only the pointer, set at start
/// ([`set_sink`]): a rollback load restores the statics, and the queue in one brought back frames sent and freed.
static OUT: OnceLock<Box<Mutex<VecDeque<Vec<u8>>>>> = OnceLock::new();
fn out() -> MutexGuard<'static, VecDeque<Vec<u8>>> {
    OUT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}
/// 120 ms.
pub const OUT_MAX: usize = 6;

/// One frame this player said, already in wire form ([`wire::encode`]); the link sends it at its next poll. Capture
/// thread.
pub fn queue_outbound(payload: Vec<u8>) {
    let mut q = out();
    while q.len() >= OUT_MAX {
        q.pop_front();
    }
    q.push_back(payload);
}

/// Every queued frame (the link's poll).
pub fn take_outbound() -> Vec<Vec<u8>> {
    out().drain(..).collect()
}

fn now_ms() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

/// The voice session: a link with voice on both sides was polled within [`SESSION_GRACE_MS`]. The link is handed
/// between threads and processes (the select's session, the keeper, the match), so the session follows the polls
/// rather than one owner: it ends a moment after the last poll of a live, voiced link (a closed link, a Slippi match).
static LAST_POLL_MS: AtomicU64 = AtomicU64::new(0);
static LOCAL_PORT: AtomicI32 = AtomicI32::new(-1);
pub const SESSION_GRACE_MS: u64 = 1500;

/// Called by every poll of a voiced link (both sides announced voice, the link is up).
pub(crate) fn session_touch(local_port: u8) {
    LOCAL_PORT.store(local_port as i32, Ordering::Relaxed);
    LAST_POLL_MS.store(now_ms(), Ordering::Relaxed);
}

/// A voiced link is up now: the microphone may be sent, voices may be heard.
pub fn session_active() -> bool {
    let t = LAST_POLL_MS.load(Ordering::Relaxed);
    t != 0 && now_ms().saturating_sub(t) < SESSION_GRACE_MS
}

/// This game's port in the voice session (-1 with none).
pub fn session_port() -> i32 {
    if session_active() {
        LOCAL_PORT.load(Ordering::Relaxed)
    } else {
        -1
    }
}

/// Tests: forget the session (a new process starts with none).
pub fn session_reset() {
    LAST_POLL_MS.store(0, Ordering::Relaxed);
    LOCAL_PORT.store(-1, Ordering::Relaxed);
    out().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden bytes, as Hero's `voice_wire.h` `encode(out, cap, 1, 0x1234, kFlagEnd, {0xAA, 0xBB, 0xCC}, 3)` writes
    /// them: 'M' 'U' 'V', version 1, port 1, sequence 0x12 0x34 (big endian), flags 1, the Opus bytes.
    #[test]
    fn golden_bytes_match_voice_wire_h() {
        let b = wire::encode(1, 0x1234, wire::FLAG_END, &[0xAA, 0xBB, 0xCC]).unwrap();
        assert_eq!(b, vec![0x4D, 0x55, 0x56, 0x01, 0x01, 0x12, 0x34, 0x01, 0xAA, 0xBB, 0xCC]);
        // the whole message: the id first
        let mut m = vec![MSG_MU_VOICE];
        m.extend_from_slice(&b);
        assert_eq!(m[0], 0xED);
        let f = wire::decode(&b).unwrap();
        assert_eq!((f.version, f.player, f.sequence, f.flags, f.opus), (1, 1, 0x1234, 1, &[0xAA, 0xBB, 0xCC][..]));
    }

    #[test]
    fn encode_limits_as_hero() {
        assert!(wire::encode(0, 0, 0, &[]).is_none());
        assert!(wire::encode(4, 0, 0, &[1]).is_none());
        assert!(wire::encode(0, 0, 2, &[1]).is_none()); // the hello is version 2 only
        assert!(wire::encode(0, 0, 0, &[0; 256]).is_none());
        assert_eq!(wire::encode(3, 0xFFFF, 0, &[0; 255]).unwrap().len(), 8 + 255);
    }

    #[test]
    fn decode_limits_as_hero() {
        let ok = wire::encode(2, 7, 0, &[9; 40]).unwrap();
        assert!(wire::decode(&ok).is_some());
        assert!(wire::decode(&ok[..8]).is_none(), "a header alone");
        let mut bad = ok.clone();
        bad[0] = b'X';
        assert!(wire::decode(&bad).is_none());
        let mut bad = ok.clone();
        bad[3] = 3;
        assert!(wire::decode(&bad).is_none(), "an unknown version");
        let mut bad = ok.clone();
        bad[4] = 4;
        assert!(wire::decode(&bad).is_none(), "port past 3");
        let mut bad = ok.clone();
        bad[7] = 2;
        assert!(wire::decode(&bad).is_none(), "the hello flag on version 1");
        // version 1 over 255 bytes: refused; version 2 up to 1275, and its hello
        let mut v1 = vec![b'M', b'U', b'V', 1, 0, 0, 0, 0];
        v1.extend(std::iter::repeat_n(0u8, 256));
        assert!(wire::decode(&v1).is_none());
        v1[3] = 2;
        assert!(wire::decode(&v1).is_some());
        let hello = [b'M', b'U', b'V', 2, 1, 0, 0, wire::FLAG_HELLO, 0];
        let f = wire::decode(&hello).unwrap();
        assert_eq!((f.version, f.flags, f.opus.len()), (2, wire::FLAG_HELLO, 1));
        let mut big = vec![b'M', b'U', b'V', 2, 0, 0, 0, 0];
        big.extend(std::iter::repeat_n(0u8, 1276));
        assert!(wire::decode(&big).is_none());
    }

    /// Melee Unlocked's build reader over our build message: field by field to the fourth byte.
    #[test]
    fn build_message_as_melee_unlocked_reads_it() {
        let b = build_message(1, CAPS4_VOICE);
        assert_eq!(b, vec![0xE0, b'M', b'U', b'B', 1, 1, 0, 0, 0, 0, 0, 0x01, 0, 0, 0, 0x02]);
        assert_eq!(caps4_of(&b), Some(CAPS4_VOICE));
        assert_eq!(caps4_of(&build_message(0, 0)), Some(0));
        // the chat lane's bit and ours together (the merged message)
        assert_eq!(caps4_of(&build_message(0, CAPS4_VOICE | 0x40)), Some(0x42));
    }

    /// A Melee Unlocked 1.0.64 build message (rules digest, shield, caps2..caps5): read through to the fourth byte.
    #[test]
    fn hero_build_message_voice_bit() {
        let mut p = vec![0xE0, b'M', b'U', b'B', 1, 0, 0, 0, 0];
        p.push(0x0A | 0x10 | 0x40); // caps: pings, ranked digest, upstream bits
        p.extend(std::iter::repeat_n(b'd', 64));
        p.extend_from_slice(&[1, 0x11, 0x22, 0x33]); // shield
        p.extend_from_slice(&[0x7F, 0xFC, 2, 0, 0x40 | 0x08 | CAPS4_VOICE, 0x07]);
        assert_eq!(caps4_of(&p).map(|c| c & CAPS4_VOICE), Some(CAPS4_VOICE));
        // a zero second byte: the reader stops before the fourth
        let mut z = p.clone();
        let at = p.len() - 6;
        z[at] = 0;
        assert_eq!(caps4_of(&z), None);
        // an older build stopping at the port colours
        assert_eq!(caps4_of(&p[..p.len() - 2]), None);
        // a build message of another version
        let mut v = p.clone();
        v[4] = 2;
        assert_eq!(caps4_of(&v), None);
    }

    #[test]
    fn outbound_is_bounded_and_never_wound_back() {
        session_reset();
        for i in 0..10u8 {
            queue_outbound(vec![i]);
        }
        let v = take_outbound();
        assert_eq!(v.len(), OUT_MAX);
        assert_eq!(v[0], vec![10 - OUT_MAX as u8]);
        assert!(take_outbound().is_empty());
        // a rollback load puts this crate's statics back as they were at the save: a frame sent since stays sent
        queue_outbound(vec![1]);
        let (at, n) = (&raw const OUT as *mut u8, size_of_val(&OUT));
        let saved = unsafe { std::slice::from_raw_parts(at, n) }.to_vec();
        assert_eq!(take_outbound().len(), 1);
        unsafe { std::ptr::copy_nonoverlapping(saved.as_ptr(), at, n) };
        assert_eq!(std::mem::ManuallyDrop::new(take_outbound()).len(), 0, "a sent (freed) frame came back");
    }
}
