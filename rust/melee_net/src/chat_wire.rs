//! Text chat on the Slippi match link: the message bytes, the text rules and the limits. Pure: no host state, no
//! sockets, so the unit tests check exactly what the game runs.
//!
//! Wire compatible with Melee Unlocked's chat (Hero's `port/runtime/hle/chat_wire.h`, GPL-2.0-or-later, 1.0.64;
//! behaviour ported here, the code written for this engine). A Melee Unlocked player and one of ours read each other's
//! lines byte for byte. The message rides `NP_MSG_MU_CHAT` (0xEC, [`crate::slippi::MSG_MU_CHAT`]) and is only ever sent
//! to a peer whose build message carried the chat capability (caps4 bit 0x40, [`crate::slippi::CAPS4_CHAT`]).
//!
//! Layout (after the 0xEC id byte):
//!
//! | bytes | field |
//! |---|---|
//! | 3 | `'M' 'U' 'T'` |
//! | 1 | version, 1 |
//! | 1 | flags: bit 0 team only; every other bit refused |
//! | 1 | sender's port 0-5 |
//! | 1 | to-mask, a bit per port (0: everyone) |
//! | 2 | sequence, big-endian |
//! | 2 | text length in bytes, big-endian |
//! | n | the text, UTF-8, already [`sanitize`]d, 1..=480 bytes |
//!
//! The sender's name is never on the wire: each receiver names the line from its own connection. Fighter icons travel
//! as `:fox:` style codes in the text and each machine draws them from its own disc. Chat never touches the game: no
//! game memory, no replay, no checksum.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeSet, VecDeque};

pub const VERSION: u8 = 1;
/// Characters (code points) per line.
pub const MAX_CHARS: usize = 120;
/// The most UTF-8 bytes [`MAX_CHARS`] can take.
pub const MAX_BYTES: usize = MAX_CHARS * 4;
pub const HEADER: usize = 11;
pub const FLAG_TEAM: u8 = 0x01;
/// Ports a sender may name (Melee Unlocked's six-seat wire).
pub const PORTS: u8 = 6;
const MAGIC: [u8; 3] = *b"MUT";

/// One chat line as it travels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub team: bool,
    /// the sender's port, 0-5
    pub sender: u8,
    /// a bit per port the line is for, 0 for everyone
    pub to: u8,
    pub seq: u16,
    pub text: String,
}

// ------------------------------------------------------------------------------------------------ text

/// One code point from `b` at `*i`, advancing `*i`; None for a byte that does not start a valid sequence (then `*i`
/// moves one byte only, so the next byte is tried on its own). Overlong forms, surrogates and values past U+10FFFF are
/// invalid.
pub fn next_code_point(b: &[u8], i: &mut usize) -> Option<u32> {
    let c = b[*i];
    if c < 0x80 {
        *i += 1;
        return Some(c as u32);
    }
    let (n, mut cp) = match c {
        _ if c & 0xE0 == 0xC0 => (1, (c & 0x1F) as u32),
        _ if c & 0xF0 == 0xE0 => (2, (c & 0x0F) as u32),
        _ if c & 0xF8 == 0xF0 => (3, (c & 0x07) as u32),
        _ => {
            *i += 1;
            return None;
        }
    };
    for k in 1..=n {
        match b.get(*i + k) {
            Some(&x) if x & 0xC0 == 0x80 => cp = (cp << 6) | (x & 0x3F) as u32,
            _ => {
                *i += 1;
                return None;
            }
        }
    }
    const LEAST: [u32; 4] = [0, 0x80, 0x800, 0x10000];
    if cp < LEAST[n] || cp > 0x10FFFF || (0xD800..=0xDFFF).contains(&cp) {
        *i += 1;
        return None;
    }
    *i += n + 1;
    Some(cp)
}

/// Characters a line never shows: controls, the direction overrides and isolates (they can turn a line around on
/// screen), invisible formatting marks. The zero-width joiner (U+200D) stays: emoji sequences are built with it; so do
/// the tag characters of subdivision flags, bar the language tag U+E0001.
pub fn hidden(cp: u32) -> bool {
    matches!(cp,
        0x00..=0x1F | 0x7F..=0x9F | 0xAD | 0x061C | 0x180E | 0x200B..=0x200C | 0x200E..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0xE0001)
}

/// White space a line folds into one plain space.
pub fn space(cp: u32) -> bool {
    matches!(cp, 0x20 | 0x09 | 0x0A | 0x0D | 0xA0 | 0x3000 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F)
}

fn push_cp(out: &mut String, cp: u32) {
    if let Some(c) = char::from_u32(cp) {
        out.push(c);
    }
}

/// What a line may hold: valid UTF-8 (broken bytes dropped), no [`hidden`] characters, every run of white space one
/// plain space, no space at either end, at most `max_chars` characters.
///
/// Melee Unlocked's version can end a line cut at exactly `max_chars` on a space, which its own receivers then refuse
/// (the text is not what sanitize makes of it). This one never ends on a space, so every line it makes is accepted by
/// both builds.
pub fn sanitize_bytes(b: &[u8], max_chars: usize) -> String {
    let mut out = String::new();
    let mut chars = 0usize;
    let mut pending_space = false;
    let mut i = 0;
    while i < b.len() && chars < max_chars {
        let Some(cp) = next_code_point(b, &mut i) else { continue };
        if space(cp) {
            pending_space = !out.is_empty();
            continue;
        }
        if hidden(cp) {
            continue;
        }
        if pending_space {
            pending_space = false;
            if chars + 1 >= max_chars {
                break; // the space would be the last character: never end a line on one
            }
            out.push(' ');
            chars += 1;
        }
        push_cp(&mut out, cp);
        chars += 1;
    }
    out
}

/// [`sanitize_bytes`] with the wire's limit.
pub fn sanitize(s: &str) -> String {
    sanitize_bytes(s.as_bytes(), MAX_CHARS)
}

/// Characters in `s` (code points).
pub fn char_count(s: &str) -> usize {
    s.chars().count()
}

/// The last character of `s` removed (one code point: a joined emoji goes one part at a time).
pub fn pop_char(s: &mut String) {
    s.pop();
}

// ------------------------------------------------------------------------------------------------ the message

/// The message bytes (without the 0xEC id). The text is sanitized on the way out; a sender port past 5 goes as 0.
pub fn encode(m: &Message) -> Vec<u8> {
    let text = sanitize(&m.text);
    let n = text.len() as u16;
    let mut out = Vec::with_capacity(HEADER + text.len());
    out.extend_from_slice(&MAGIC);
    out.push(VERSION);
    out.push(if m.team { FLAG_TEAM } else { 0 });
    out.push(if m.sender < PORTS { m.sender } else { 0 });
    out.push(m.to);
    out.extend_from_slice(&m.seq.to_be_bytes());
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(text.as_bytes());
    out
}

/// A message, or None. Refused, never repaired: another version, an unknown flag bit (a later layout is never half
/// read), a sender past port 5, a length that does not match the bytes, an empty text or one that is not already what
/// [`sanitize`] makes of it.
pub fn decode(b: &[u8]) -> Option<Message> {
    if b.len() < HEADER || b[..3] != MAGIC || b[3] != VERSION || b[4] & !FLAG_TEAM != 0 || b[5] >= PORTS {
        return None;
    }
    let n = u16::from_be_bytes([b[9], b[10]]) as usize;
    if n == 0 || n > MAX_BYTES || b.len() != HEADER + n {
        return None;
    }
    let text = std::str::from_utf8(&b[HEADER..]).ok()?;
    if sanitize(text) != text {
        return None;
    }
    Some(Message { team: b[4] & FLAG_TEAM != 0, sender: b[5], to: b[6], seq: u16::from_be_bytes([b[7], b[8]]), text: text.to_string() })
}

// ------------------------------------------------------------------------------------------------ limits

/// At most `count` events in any `window_ms`. The sender's own limit is 3 lines in 5 s; each sender's limit on the
/// receiving side is 5 in 5 s (a link can bunch lines up).
#[derive(Clone, Debug)]
pub struct RateLimit {
    count: usize,
    window_ms: u64,
    times: VecDeque<u64>,
}

impl RateLimit {
    pub fn new(count: usize, window_ms: u64) -> RateLimit {
        RateLimit { count, window_ms, times: VecDeque::new() }
    }
    pub fn sender() -> RateLimit {
        RateLimit::new(3, 5000)
    }
    pub fn receiver() -> RateLimit {
        RateLimit::new(5, 5000)
    }
    pub fn allow(&mut self, now_ms: u64) -> bool {
        while self.times.front().is_some_and(|&t| now_ms.saturating_sub(t) >= self.window_ms) {
            self.times.pop_front();
        }
        if self.times.len() >= self.count {
            return false;
        }
        self.times.push_back(now_ms);
        true
    }
    /// How long until [`RateLimit::allow`] can say yes again (0: now).
    pub fn wait_ms(&self, now_ms: u64) -> u64 {
        match self.times.front() {
            Some(&t) if self.times.len() >= self.count => (t + self.window_ms).saturating_sub(now_ms),
            _ => 0,
        }
    }
}

// ------------------------------------------------------------------------------------------------ hiding words

/// A character as the word filter reads it: the usual look-alike digits and symbols as their letter, lowercase.
pub fn fold_char(c: char) -> char {
    match c {
        '0' => 'o',
        '1' | '!' | '|' => 'i',
        '3' => 'e',
        '4' | '@' => 'a',
        '5' | '$' => 's',
        '7' | '+' => 't',
        '8' => 'b',
        '9' => 'g',
        c => c.to_ascii_lowercase(),
    }
}

/// A word as the filter compares it: folded, letters only, a run of one letter counted once ("fuuuck" = "fuck").
pub fn fold_word(w: &str) -> String {
    let mut out = String::new();
    for c in w.chars().map(fold_char).filter(|c| c.is_ascii_alphabetic()) {
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// A word list: one word a line, `#` starts a comment, words shorter than two letters (once folded) dropped.
pub fn parse_word_list(text: &str) -> BTreeSet<String> {
    text.lines().map(|l| fold_word(l.split('#').next().unwrap_or(""))).filter(|w| w.len() >= 2).collect()
}

fn word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'@' | b'$' | b'!' | b'|' | b'+')
}

/// `text` with every listed word shown as asterisks, one per character: whole ASCII words only, in any case, with
/// look-alike spellings and repeated letters, and the plural / -ing / -er / -ers / -ed forms of a listed word. A
/// trailing `!` or `|` is punctuation, not a letter.
pub fn mask_words(text: &str, words: &BTreeSet<String>) -> String {
    if words.is_empty() {
        return text.to_string();
    }
    let mut b = text.as_bytes().to_vec();
    let mut i = 0;
    while i < b.len() {
        if !word_byte(b[i]) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < b.len() && word_byte(b[j]) {
            j += 1;
        }
        let mut k = j;
        while k > i && matches!(b[k - 1], b'!' | b'|') {
            k -= 1;
        }
        if k > i {
            let f = fold_word(std::str::from_utf8(&b[i..k]).unwrap_or(""));
            let hit = words.contains(&f)
                || ["s", "es", "ing", "er", "ers", "ed"]
                    .iter()
                    .any(|sx| f.len() > sx.len() + 2 && f.ends_with(sx) && words.contains(&f[..f.len() - sx.len()]));
            if hit {
                b[i..k].fill(b'*');
            }
        }
        i = j;
    }
    // only ASCII bytes were replaced by ASCII, so this is still UTF-8
    String::from_utf8(b).unwrap_or_else(|_| text.to_string())
}

// ------------------------------------------------------------------------------------------------ fighter icons

/// The `:name:` codes a line may carry and the fighter each draws (Slippi's character number, 0-25). Part of the wire:
/// a Melee Unlocked player's `:ics:` must draw the same fighter here.
pub const ICON_CODES: [(&str, u8); 26] = [
    ("falcon", 0),
    ("dk", 1),
    ("fox", 2),
    ("gnw", 3),
    ("kirby", 4),
    ("bowser", 5),
    ("link", 6),
    ("luigi", 7),
    ("mario", 8),
    ("marth", 9),
    ("mewtwo", 10),
    ("ness", 11),
    ("peach", 12),
    ("pikachu", 13),
    ("ics", 14),
    ("puff", 15),
    ("samus", 16),
    ("yoshi", 17),
    ("zelda", 18),
    ("sheik", 19),
    ("falco", 20),
    ("ylink", 21),
    ("doc", 22),
    ("roy", 23),
    ("pichu", 24),
    ("ganon", 25),
];

/// The fighter of the `:code:` starting at byte `i` of `s`, with the code's length in bytes; None when there is none.
pub fn icon_at(s: &str, i: usize) -> Option<(u8, usize)> {
    let rest = s.as_bytes().get(i..)?;
    if rest.first() != Some(&b':') {
        return None;
    }
    let end = rest[1..].iter().position(|&c| c == b':')? + 1;
    if end == 1 || end - 1 > 8 {
        return None;
    }
    let name = &rest[1..end];
    ICON_CODES.iter().find(|(c, _)| c.as_bytes() == name).map(|&(_, f)| (f, end + 1))
}

/// A line split into what is drawn: text runs and fighter icons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Icon(u8),
}

/// `s` as text runs and the fighter icons its `:codes:` name.
pub fn pieces(s: &str) -> Vec<Piece<'_>> {
    let mut out = vec![];
    let (mut from, mut i) = (0, 0);
    while i < s.len() {
        if let Some((f, n)) = icon_at(s, i) {
            if i > from {
                out.push(Piece::Text(&s[from..i]));
            }
            out.push(Piece::Icon(f));
            i += n;
            from = i;
        } else {
            i += s[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if from < s.len() {
        out.push(Piece::Text(&s[from..]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    // Golden vectors, built by hand from Melee Unlocked's chat_wire.h layout ('M' 'U' 'T', version 1, flags, sender,
    // to, seq BE, len BE, text): any change here breaks chat with Melee Unlocked players.
    #[test]
    fn golden_everyone() {
        let m = Message { team: false, sender: 1, to: 0, seq: 1, text: "gg".into() };
        assert_eq!(hex(&encode(&m)), "4d5554010001000001000267 67".replace(' ', ""));
        assert_eq!(decode(&encode(&m)), Some(m));
    }

    #[test]
    fn golden_team_utf8() {
        // team line from port 3 to ports 1 and 3 (mask 0b1010), seq 0x0102, "gl :fox: \u{1F44D}"
        let m = Message { team: true, sender: 3, to: 0x0A, seq: 0x0102, text: "gl :fox: \u{1F44D}".into() };
        let b = encode(&m);
        let mut want = vec![b'M', b'U', b'T', 1, 1, 3, 0x0A, 0x01, 0x02, 0x00, 13];
        want.extend_from_slice(b"gl :fox: ");
        want.extend_from_slice(&[0xF0, 0x9F, 0x91, 0x8D]);
        assert_eq!(b, want);
        assert_eq!(decode(&b), Some(m));
    }

    #[test]
    fn golden_sanitized_on_the_way_out() {
        // leading/trailing space dropped, the tab and NBSP run one space, the RLO override and NUL gone
        let m = Message { sender: 0, seq: 0xFFFF, text: "  hi\t\u{A0} there\u{202E}\u{0}  ".into(), ..Default::default() };
        assert_eq!(hex(&encode(&m)), format!("4d555401000000ffff0008{}", hex(b"hi there")));
    }

    #[test]
    fn decode_refusals() {
        let good = encode(&Message { text: "ok".into(), ..Default::default() });
        assert!(decode(&good).is_some());
        let with = |at: usize, v: u8| {
            let mut b = good.clone();
            b[at] = v;
            b
        };
        assert!(decode(&with(0, b'X')).is_none()); // magic
        assert!(decode(&with(3, 2)).is_none()); // version
        assert!(decode(&with(4, 2)).is_none()); // unknown flag bit
        assert!(decode(&with(5, 6)).is_none()); // port past 5
        assert!(decode(&with(10, 3)).is_none()); // length mismatch
        assert!(decode(&good[..HEADER]).is_none()); // empty
        assert!(decode(&good[..5]).is_none());
        // not already sanitized: a leading space, a control, broken UTF-8
        for t in [&b" ok"[..], b"o\x01", b"o\xFF"] {
            let mut b = good[..HEADER].to_vec();
            b[10] = t.len() as u8;
            b.extend_from_slice(t);
            assert!(decode(&b).is_none(), "{t:?}");
        }
        // too long: 481 bytes
        let mut b = good[..HEADER].to_vec();
        b[9] = (481u16 >> 8) as u8;
        b[10] = 481u16 as u8;
        b.extend(std::iter::repeat_n(b'a', 481));
        assert!(decode(&b).is_none());
    }

    #[test]
    fn sanitize_rules() {
        assert_eq!(sanitize("a\u{200D}b"), "a\u{200D}b"); // the joiner stays
        assert_eq!(sanitize("a\u{200B}b"), "ab");
        assert_eq!(sanitize("a \u{3000}\n b"), "a b");
        assert_eq!(sanitize_bytes(b"a\xC0\xAFb", 120), "ab"); // overlong '/' dropped
        assert_eq!(sanitize_bytes(b"\xED\xA0\x80x", 120), "x"); // a surrogate
        assert_eq!(sanitize_bytes(b"\xE2\x82x", 120), "x"); // a cut sequence: its bytes go one by one
        let long: String = "ab ".repeat(100);
        let s = sanitize(&long);
        assert_eq!(char_count(&s), 119); // cut where the 120th character would have been a space
        assert!(!s.ends_with(' '));
        assert_eq!(char_count(&sanitize(&"x".repeat(500))), 120);
        let e = "\u{1F525}".repeat(130);
        assert_eq!(char_count(&sanitize(&e)), 120);
        assert_eq!(encode(&Message { text: e, ..Default::default() }).len(), HEADER + 480);
    }

    #[test]
    fn pop_and_count() {
        let mut s = String::from("a\u{1F44B}");
        assert_eq!(char_count(&s), 2);
        pop_char(&mut s);
        assert_eq!(s, "a");
    }

    #[test]
    fn rate_limit() {
        let mut r = RateLimit::sender();
        assert!(r.allow(0) && r.allow(100) && r.allow(200));
        assert!(!r.allow(300));
        assert_eq!(r.wait_ms(300), 4700);
        assert!(r.allow(5000));
        assert!(!r.allow(5050));
        assert!(r.allow(5100));
    }

    #[test]
    fn masking() {
        let w = parse_word_list("# comment\ndarn\nheck # trailing\nx\n");
        assert_eq!(w.len(), 2);
        assert_eq!(mask_words("well DARN it", &w), "well **** it");
        assert_eq!(mask_words("d4rrrn!", &w), "******!");
        assert_eq!(mask_words("darned heckers", &w), "****** *******");
        assert_eq!(mask_words("darnation", &w), "darnation"); // whole words only
        assert_eq!(mask_words("h\u{e9}ck darn", &w), "h\u{e9}ck ****");
    }

    #[test]
    fn icons() {
        assert_eq!(icon_at(":fox: x", 0), Some((2, 5)));
        assert_eq!(icon_at(":ics:", 0), Some((14, 5)));
        assert_eq!(icon_at(":nope:", 0), None);
        assert_eq!(icon_at("::", 0), None);
        assert_eq!(pieces("hi :marth::fox:!"), vec![Piece::Text("hi "), Piece::Icon(9), Piece::Icon(2), Piece::Text("!")]);
        assert_eq!(pieces("a :b: \u{e9}"), vec![Piece::Text("a :b: \u{e9}")]);
    }
}
