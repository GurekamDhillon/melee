//! The Slippi online select's quick chat (Melee Unlocked parity A38): the D-pad message window and the incoming
//! message bubbles. Behaviour follows Hero's `mu_slippi_chat.c` (Melee Unlocked, GPLv3, ported with permission), the
//! native form of the chat in Slippi's SlippiCSS.dat (Slippi's `Core/Notifications` and `Scenes/CSS/Chat`).
//!
//! On the online select a D-pad press opens a window of four messages (the pressed direction's page, built from the
//! slpCSS `chat_select` joint); a second D-pad press sends that message, B closes the window, and 150 frames without
//! a press close it too. A send rides the select's Slippi link (`MSG_CHAT_MESSAGE`, `melee/src/slippi_css_host.rs`);
//! the link hands back this side's echo and the opponent's messages, and each becomes a bubble (the slpCSS `chat_msg`
//! joint set) stacked at the top left: 20 frames in, 170 shown, 20 out. At most 4 of this player's bubbles at once
//! (2 with more than one opponent), 10 in all.
//!
//! The message words are each player's own 16 (Slippi's user.json `chatMessages`, the opponent's from matchmaking),
//! Slippi's default 16 where a player has none. The host keeps them in [`SHARED`] as the game's text (Shift-JIS, 51
//! bytes a message, Slippi's C3 reply layout); unlike the console's one C3 at the select's load, the screen reads them
//! when it draws, so an opponent matched after the select opened shows their own words.
//!
//! Not ported: the Zelda / Sheik selector and the rank display of the same module (see the reference), widescreen
//! placement (the reference's widescreen flag is never set either).
//!
//! View-only: nothing here writes the select's fighter, colour, stage or any sim state. Its GObjs and JObjs are the
//! select scene's own (freed with the scene); its state is the scene's statics, reset at every select entry, and the
//! host cell [`SHARED`] (off the rollback image).
#![allow(clippy::missing_safety_doc, static_mut_refs)]

use super::slippi_css::HostCell;
use melee_types::*;
use std::vec::Vec;

pub const PLAYERS: usize = 4;
pub const MESSAGES: usize = 16;
/// One message in the C3 reply: 25 characters of Shift-JIS and the terminator.
pub const MSG_LEN: usize = 51;
/// Frames without a press that close the window (2.5 s).
pub const WINDOW_FRAMES: i32 = 150;
/// Frames the window waits after a refused send before it takes another (0.2 s).
pub const SEND_GAP: i32 = 12;
/// A bubble's show and hide animation length; it stays up 8.5 times that in between.
pub const BUBBLE_FRAMES: i32 = 20;
/// This player's bubbles up at once (halved with more than one opponent).
pub const MAX_OWN: i32 = 4;
/// Bubble rows (Slippi's notification set).
pub const SLOTS: usize = 10;
/// The message id a player with chat switched off answers with ("has chat disabled").
pub const ID_DISABLED: u8 = 0x10;
/// Common menu sounds (`lbAudioAx_80024030`) and the global new-message sound.
pub const SFX_OPEN: i32 = 2;
pub const SFX_BLOCKED: i32 = 3;
pub const SFX_MESSAGE: i32 = 0xB7;

const UP: u32 = HSD_PAD_DPADUP as u32;
const LEFT: u32 = HSD_PAD_DPADLEFT as u32;
const RIGHT: u32 = HSD_PAD_DPADRIGHT as u32;
const DOWN: u32 = HSD_PAD_DPADDOWN as u32;
const B: u32 = HSD_PAD_B as u32;

/// Slippi's default messages (Slippi Dolphin `SlippiUser::defaultChatMessages`, Hero's `GetDefaultChatMessages`),
/// four to a page: Up, Left, Right, Down.
pub const DEFAULT_MESSAGES: [&str; MESSAGES] = [
    "ggs", "one more", "brb", "good luck", "well played", "that was fun", "thanks", "too good", "sorry", "my b", "lol",
    "wow", "gotta go", "one sec", "let's play again later", "bad connection",
];

/// The window's page titles (Slippi's `Text.c` headers), by page.
const PAGE_TITLES: [&str; 4] = ["Page: Up", "Page: Left", "Page: Right", "Page: Down"];

// ---------------------------------------------------------------------------------------------------------------
// pure parts (tested)

/// A D-pad bit's page or message index: Up 0, Left 1, Right 2, Down 3 (`GetGroupIndex`).
pub fn dpad_index(bit: u32) -> Option<usize> {
    match bit {
        UP => Some(0),
        LEFT => Some(1),
        RIGHT => Some(2),
        DOWN => Some(3),
        _ => None,
    }
}

/// The message table slot of a wire id (`(page bit << 4) | message bit`, `GetChatText`): page index * 4 + message
/// index. None for an id no D-pad pair makes (the disabled answer included).
pub fn slot_of(id: u8) -> Option<usize> {
    Some(dpad_index((id >> 4) as u32)? * 4 + dpad_index((id & 0xF) as u32)?)
}

/// An id the select shows (`UpdateChatNotifications`' test; Slippi Dolphin's `ReadChatMessage` allows the same 17).
pub fn valid_id(id: u8) -> bool {
    dpad_index((id >> 4) as u32).is_some() && (dpad_index((id & 0xF) as u32).is_some() || id == ID_DISABLED)
}

/// The D-pad press the chat reads this frame (`PadGetChatInput`): Up, Left, Right, Down in that order, then B when
/// the window is open.
pub fn chat_press(trigger: u32, window_open: bool) -> Option<u32> {
    [UP, LEFT, RIGHT, DOWN].into_iter().find(|b| trigger & b != 0).or((window_open && trigger & B != 0).then_some(B))
}

/// Shift-JIS fullwidth form of an ASCII punctuation mark (Slippi Dolphin's `ConvertNarrowSpecialSHIFTJIS`): the
/// menu font has no narrow punctuation.
fn sjis_punct(c: u8) -> Option<u16> {
    Some(match c {
        b'!' => 0x8149,
        b'"' => 0x8168,
        b'#' => 0x8194,
        b'$' => 0x8190,
        b'%' => 0x8193,
        b'&' => 0x8195,
        b'\'' => 0x8166,
        b'(' => 0x8169,
        b')' => 0x816A,
        b'*' => 0x8196,
        b'+' => 0x817B,
        b',' => 0x8143,
        b'-' => 0x817C,
        b'.' => 0x8144,
        b'/' => 0x815E,
        b':' => 0x8146,
        b';' => 0x8147,
        b'<' => 0x8183,
        b'=' => 0x8181,
        b'>' => 0x8184,
        b'?' => 0x8148,
        b'@' => 0x8197,
        b'[' => 0x816D,
        b'\\' => 0x815F,
        b']' => 0x816E,
        b'^' => 0x814F,
        b'_' => 0x8151,
        b'`' => 0x814D,
        b'{' => 0x816F,
        b'|' => 0x8162,
        b'}' => 0x8170,
        b'~' => 0x8160,
        _ => return None,
    })
}

/// The Shift-JIS code of a character the menu font can draw beyond ASCII: the kana and the ideographic space and
/// stops (the font's other glyphs are 23 kanji, read as unknown here). None: not one of them.
fn sjis_wide(c: char) -> Option<u16> {
    let u = c as u32;
    Some(match u {
        0x3000 => 0x8140,
        0x3001 => 0x8141,
        0x3002 => 0x8142,
        // hiragana, in Shift-JIS order from 0x829F
        0x3041..=0x3093 => 0x829F + (u - 0x3041) as u16,
        // katakana from 0x8340, skipping 0x837F
        0x30A1..=0x30DE => 0x8340 + (u - 0x30A1) as u16,
        0x30DF..=0x30F6 => 0x8380 + (u - 0x30DF) as u16,
        // fullwidth ASCII forms: as their narrow letters / marks
        0xFF01..=0xFF5E => return ascii_code((u - 0xFEE0) as u8),
        _ => return None,
    })
}

/// An ASCII character as the code the table holds: letters, digits and space stay one byte, punctuation becomes its
/// fullwidth pair.
fn ascii_code(c: u8) -> Option<u16> {
    if c.is_ascii_alphanumeric() || c == b' ' {
        Some(c as u16)
    } else {
        sjis_punct(c)
    }
}

/// A player's text as the game's (Slippi Dolphin's `ConvertStringForGame`): at most `chars` characters, Shift-JIS,
/// zero-padded to `out.len()`. A character the menu font cannot draw becomes a space, as the bubble shows it.
pub fn game_text(s: &str, chars: usize, out: &mut [u8]) {
    out.fill(0);
    let mut n = 0;
    for c in s.chars().take(chars) {
        let code = if c.is_ascii() { ascii_code(c as u8) } else { sjis_wide(c) }.unwrap_or(b' ' as u16);
        let wide = code.to_be_bytes();
        let bytes: &[u8] = if code > 0xFF { &wide } else { &wide[1..] };
        // the last byte stays the terminator
        if n + bytes.len() >= out.len() {
            break;
        }
        out[n..n + bytes.len()].copy_from_slice(bytes);
        n += bytes.len();
    }
}

/// One player's 16 messages as the C3 reply holds them: `words` when it has all 16, else Slippi's defaults
/// (`handle_get_player_settings`: a list of another length is not used).
pub fn message_table(words: &[String]) -> [[u8; MSG_LEN]; MESSAGES] {
    let mut t = [[0u8; MSG_LEN]; MESSAGES];
    for (i, row) in t.iter_mut().enumerate() {
        let w = if words.len() == MESSAGES { words[i].as_str() } else { DEFAULT_MESSAGES[i] };
        game_text(w, 25, row);
    }
    t
}

/// The window's state (`ChatWindowData`): its page, the frames until it closes, the frames since the last refused
/// send, and whether its text is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub page: u32,
    pub frames_left: i32,
    pub since_send: i32,
    pub built: bool,
}

/// What the window does this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinAct {
    /// First frame: draw the page.
    Build,
    Stay,
    Close,
    /// Send this id, then close.
    Send(u8),
    /// Too many bubbles of this player up: the "error" sound, the window stays.
    Blocked,
}

impl Window {
    /// `CreateAndOpenChatWindow`: a send is allowed at once.
    pub fn open(page: u32) -> Self {
        Window { page, frames_left: WINDOW_FRAMES, since_send: SEND_GAP, built: false }
    }

    /// `UpdateChatWindow`, one frame: `press` from [`chat_press`] (window open), `can_add` whether this player may
    /// put up another bubble.
    pub fn step(&mut self, press: Option<u32>, can_add: bool) -> WinAct {
        self.since_send += 1;
        if !self.built {
            self.built = true;
            return WinAct::Build;
        }
        self.frames_left -= 1;
        match press {
            Some(B) => return WinAct::Close,
            Some(msg) => {
                // a press inside the gap after a refused send is not read (and the timeout is not checked either)
                if self.since_send < SEND_GAP {
                    return WinAct::Stay;
                }
                self.since_send = 0;
                if !can_add {
                    return WinAct::Blocked;
                }
                return WinAct::Send(((self.page << 4) + msg) as u8);
            }
            None => {}
        }
        if self.frames_left <= 0 {
            WinAct::Close
        } else {
            WinAct::Stay
        }
    }
}

/// The bubble rows in use (`notification_set` and `GetNextNotificationMessageID`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slots {
    pub used: [bool; SLOTS],
    pub last: i32,
}

impl Default for Slots {
    fn default() -> Self {
        Slots { used: [false; SLOTS], last: -1 }
    }
}

impl Slots {
    pub fn active(&self) -> usize {
        self.used.iter().filter(|u| **u).count()
    }
    /// The row after the last one given if it is free (none if it is taken), or the first free row once the last
    /// one given was the bottom: rows fill downward and start over at the top only when the stack has reached the
    /// bottom.
    pub fn take(&mut self) -> Option<usize> {
        if self.active() >= SLOTS {
            return None;
        }
        let next = (self.last + 1) as usize;
        let pick = if next < SLOTS {
            (!self.used[next]).then_some(next)
        } else {
            self.used.iter().position(|u| !*u)
        }?;
        self.used[pick] = true;
        self.last = pick as i32;
        Some(pick)
    }
    /// A bubble gone: its row is free; with none left the stack starts at the top again.
    pub fn free(&mut self, row: usize) {
        self.used[row] = false;
        if self.active() == 0 {
            self.last = -1;
        }
    }
}

/// A bubble's phase (`UpdateNotificationMessage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Idle,
    Cleanup,
}

/// What a bubble's frame changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BubbleEv {
    None,
    /// The show animation ended: the text appears.
    ShowText,
    /// Time is up: the text goes, the hide animation starts.
    Hide,
    /// The hide animation ended: the bubble is freed.
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Life {
    pub phase: Phase,
    pub frames_left: i32,
}

impl Default for Life {
    fn default() -> Self {
        Life { phase: Phase::Starting, frames_left: BUBBLE_FRAMES }
    }
}

impl Life {
    /// One frame. A phase lasts its count plus one frame (the reference tests the count before taking one off).
    pub fn tick(&mut self) -> BubbleEv {
        let left = self.frames_left;
        self.frames_left -= 1;
        if left > 0 {
            return BubbleEv::None;
        }
        match self.phase {
            Phase::Starting => {
                self.phase = Phase::Idle;
                // (int) (20 * 8.5)
                self.frames_left = BUBBLE_FRAMES * 17 / 2;
                BubbleEv::ShowText
            }
            Phase::Idle => {
                self.phase = Phase::Cleanup;
                self.frames_left = BUBBLE_FRAMES;
                BubbleEv::Hide
            }
            Phase::Cleanup => BubbleEv::Done,
        }
    }
}

/// This player may put up another bubble (`CanAddNewChatMessage`): a row is free and fewer than [`MAX_OWN`] of
/// their bubbles are up (half that with more than one opponent).
pub fn can_add_own(slots: &Slots, own: i32, remote_players: u8) -> bool {
    let max = if remote_players > 1 { MAX_OWN / 2 } else { MAX_OWN };
    slots.active() < SLOTS && own < max
}

/// A player's name colour in a bubble (Slippi's port colours: red, blue, yellow, green).
pub fn player_color(player: u8) -> (u8, u8, u8) {
    match player {
        1 => (59, 189, 255),
        2 => (255, 203, 4),
        3 => (0, 178, 2),
        _ => (229, 76, 76),
    }
}

/// SIS text opcodes the bubble string uses.
const SIS_COLOR: u8 = 0x0C;
const SIS_LEFT: u8 = 0x12;
const SIS_KERN: u8 = 0x16;
const SIS_SPACE: u8 = 0x1A;
/// A bubble's SIS buffer (Slippi's `SYSTEXT_SIZE`).
pub const BUBBLE_SIS: usize = 400;

/// Appends the menu-font glyph of each character of game text `s` (Shift-JIS: a byte above 0x80 starts a pair; a
/// letter or digit is its fullwidth pair) to `out`; a character the font has no glyph for, and the space, are a SIS
/// space. The glyph codes are the game's own (`HSD_SisLib_8040C680` by `lbl_8040C8C0`), as `HSD_SisLib_803A67EC`
/// finds them.
fn push_glyphs(out: &mut Vec<u8>, s: &[u8]) {
    use melee_runtime::tu::hsd_3A76::{lbl_8040C8C0, HSD_SisLib_8040C680, HSD_SisLib_FontAtlas_COUNT};
    let mut i = 0;
    while i < s.len() && s[i] != 0 {
        let mut code = s[i] as u16;
        if s[i] > 0x80 && i + 1 < s.len() {
            code = u16::from_be_bytes([s[i], s[i + 1]]);
            i += 1;
        }
        i += 1;
        let code = match code as u8 {
            c @ b'0'..=b'9' | c @ b'A'..=b'Z' if code < 0x80 => 0x8200 | (c as u16 + 0x1F),
            c @ b'a'..=b'z' if code < 0x80 => 0x8200 | (c as u16 + 0x20),
            c if code < 0x80 => sjis_punct(c).unwrap_or(0),
            _ => code,
        };
        let hit = (0..HSD_SisLib_FontAtlas_COUNT).find(|&k| u16::from_be_bytes([lbl_8040C8C0[k * 2], lbl_8040C8C0[k * 2 + 1]]) == code);
        match hit {
            // the ideographic space is a glyph in the table; the reference's ASCII space is a SIS space
            Some(k) if code != 0 => out.extend_from_slice(&[HSD_SisLib_8040C680[k * 2], HSD_SisLib_8040C680[k * 2 + 1]]),
            _ => out.push(SIS_SPACE),
        }
    }
}

/// A bubble's SIS string (`BuildChatTextData`): left-aligned, kerned, the name in the player's colour, then the
/// message in white; `message` None: the name and "has chat disabled". Cut to [`BUBBLE_SIS`] with its terminator.
pub fn bubble_sis(name: &[u8], player: u8, message: Option<&[u8]>) -> Vec<u8> {
    let mut o = vec![SIS_LEFT, SIS_KERN];
    let color = |o: &mut Vec<u8>, (r, g, b): (u8, u8, u8)| o.extend_from_slice(&[SIS_COLOR, r, g, b]);
    match message {
        None => {
            color(&mut o, (0, 178, 2));
            push_glyphs(&mut o, name);
            o.push(SIS_SPACE);
            color(&mut o, (255, 255, 255));
            push_glyphs(&mut o, b"has chat disabled");
        }
        Some(m) => {
            color(&mut o, player_color(player));
            push_glyphs(&mut o, name);
            push_glyphs(&mut o, b":");
            o.push(SIS_SPACE);
            color(&mut o, (255, 255, 255));
            push_glyphs(&mut o, m);
        }
    }
    o.truncate(BUBBLE_SIS - 1);
    o.push(0);
    o
}

// ---------------------------------------------------------------------------------------------------------------
// the host cell

/// Bubbles queued for the screen (the MSRB's chat fields, one taken a frame).
pub const INBOX: usize = 8;

/// What the select's session (melee/src/slippi_css_host.rs) and the screen share. Off the rollback image, no heap.
#[derive(Clone, Copy)]
pub struct Shared {
    /// This player's own 16 (user.json), kept for the table of whatever index the link gives them.
    pub mine: [[u8; MSG_LEN]; MESSAGES],
    /// The C3 reply: every player's 16, by player index.
    pub tables: [[[u8; MSG_LEN]; MESSAGES]; PLAYERS],
    /// Players' names as the game's text (15 characters, Slippi's MSRB names), by player index.
    pub names: [[u8; 31]; PLAYERS],
    /// This side's player index, and the opponents on the link.
    pub local: u8,
    pub remote_players: u8,
    /// The window's send for the session to put on the link (0: none; Slippi's BB).
    pub outbox: u8,
    /// (player, id) to show, oldest first.
    pub inbox: [(u8, u8); INBOX],
    pub n_in: usize,
}

impl Default for Shared {
    fn default() -> Self {
        let d = message_table(&[]);
        Shared { mine: d, tables: [d; PLAYERS], names: [[0; 31]; PLAYERS], local: 0, remote_players: 0, outbox: 0, inbox: [(0, 0); INBOX], n_in: 0 }
    }
}

pub static SHARED: HostCell<Shared> = HostCell::new(&melee_hoststate::SELECT_CHAT, Shared::default);

/// The signed-in player's messages (user.json `chatMessages`; empty: Slippi's defaults).
pub fn set_own_messages(words: &[String]) {
    let t = message_table(words);
    SHARED.with(|s| {
        s.mine = t;
        let l = s.local as usize & 3;
        s.tables[l] = t;
    });
}

/// The link to the opponent is up: who is who, their names and the opponent's messages (from matchmaking; empty:
/// Slippi's defaults). Any send queued before the link is dropped.
pub fn set_link(local: u8, remote: u8, local_name: &str, remote_name: &str, remote_words: &[String]) {
    let rt = message_table(remote_words);
    SHARED.with(|s| {
        let d = message_table(&[]);
        s.tables = [d; PLAYERS];
        s.names = [[0; 31]; PLAYERS];
        s.local = local & 3;
        s.tables[s.local as usize] = s.mine;
        game_text(local_name, 15, &mut s.names[s.local as usize]);
        if remote & 3 != s.local {
            s.tables[remote as usize & 3] = rt;
            game_text(remote_name, 15, &mut s.names[remote as usize & 3]);
        }
        s.remote_players = 1;
        s.outbox = 0;
    });
}

/// The session's side: the window's pending send, taken.
pub fn take_send() -> Option<u8> {
    SHARED.with(|s| (s.outbox != 0).then(|| core::mem::take(&mut s.outbox)))
}

/// The session's side: a message to show (this side's echo after a send, or one from the link). Ids the select does
/// not draw are dropped; with the queue full the oldest goes.
pub fn push_shown(player: u8, id: u8) -> bool {
    if player as usize >= PLAYERS || !valid_id(id) {
        return false;
    }
    SHARED.with(|s| {
        if s.n_in == INBOX {
            s.inbox.copy_within(1.., 0);
            s.n_in -= 1;
        }
        s.inbox[s.n_in] = (player, id);
        s.n_in += 1;
    });
    true
}

fn take_shown() -> Option<(u8, u8)> {
    SHARED.with(|s| {
        if s.n_in == 0 {
            return None;
        }
        let first = s.inbox[0];
        s.inbox.copy_within(1.., 0);
        s.n_in -= 1;
        Some(first)
    })
}

// ---------------------------------------------------------------------------------------------------------------
// the screen (game thread)

/// The slpCSS symbol's chat part as `melee_engine::dat_custom` decodes it (`custom:slpcss`): the `chat_select`
/// struct's joint (its first word) and the `chat_msg` joint set.
#[repr(C)]
pub struct SlpCss {
    pub chat_window: *mut HSD_Joint,
    pub chat_message: *mut DynamicModelDesc,
}

struct Bubble {
    gobj: *mut HSD_GObj,
    text: *mut HSD_Text,
    player: u8,
    life: Life,
}

static mut SLPCSS: *mut SlpCss = core::ptr::null_mut();
static mut STARTED: bool = false;
static mut PORT: usize = 0;
static mut WINDOW: Option<(Window, *mut HSD_GObj, *mut HSD_Text)> = None;
static mut BUBBLES: [Option<Bubble>; SLOTS] = [const { None }; SLOTS];
static mut ROWS: Slots = Slots { used: [false; SLOTS], last: -1 };
static mut OWN: i32 = 0;
static mut OTHERS: i32 = 0;
/// The bubbles' SIS strings: the text objects point into these (host memory: nothing frees them with the text).
static mut SIS: [[u8; BUBBLE_SIS]; SLOTS] = [[0; BUBBLE_SIS]; SLOTS];

/// The window is up (the reference's `chat_window_opened` byte of the select's data table).
pub fn window_open() -> bool {
    unsafe { WINDOW.is_some() }
}

/// End of `mnCharSel_Scene_OnEnter` on the online select (`InitOnlineCSS`): the scene's last objects went with the
/// old scene without their destructors, so everything starts over; the slpCSS model file is loaded (the scene's heap
/// holds it: loaded again at every select entry, the rematch's in-memory one too).
pub unsafe fn enter() {
    use super::mncharsel::ext;
    SLPCSS = core::ptr::null_mut();
    STARTED = false;
    WINDOW = None;
    BUBBLES = [const { None }; SLOTS];
    ROWS = Slots::default();
    OWN = 0;
    OTHERS = 0;
    SHARED.with(|s| {
        s.outbox = 0;
        s.n_in = 0;
    });
    // The models come from slpCSS.dat, the file Hero's SceneLoadCSS loads (Slippi v3.5.0's, served by the system-file
    // layer whenever the Slippi menus are). Slippi 3.7.0's SlippiCSS_gui.dat has the same symbol, but 14 of its
    // pointers are `slp:` externs into MnSlChr.usd / IfVsCam.usd / MnMaAll.usd that Slippi's own loader patches in and
    // nothing here resolves (lbArchive_InitializeDAT locates every extern at null): the bubble's PObj vertex list and
    // the window's materials and textures read as null, and the first bubble's draw faulted in setupArrayDesc (owner
    // crash, 0.1.0 Dec 12). So SlippiCSS_gui.dat is only a fallback, and either file's models must be whole.
    for file in [c"slpCSS.dat", c"SlippiCSS_gui.dat"] {
        if melee_runtime::tu::lbfile::ext::DVDConvertPathToEntrynum(file.as_ptr()) < 0 {
            continue;
        }
        let name = file.to_str().unwrap_or("?");
        let ar = ext::lbArchive_LoadArchive(file.as_ptr());
        let css = if ar.is_null() { core::ptr::null_mut() } else { ext::HSD_ArchiveGetPublicAddress(ar, c"slpCSS".as_ptr()) as *mut SlpCss };
        if css.is_null() || (*css).chat_window.is_null() || (*css).chat_message.is_null() {
            eprintln!("online css: chat: {name} has no chat models");
            continue;
        }
        if let Err(why) = model_whole((*css).chat_window).and_then(|_| model_whole((*(*css).chat_message).joint)) {
            eprintln!("online css: chat: {name}'s chat models are not whole ({why}), not used");
            continue;
        }
        SLPCSS = css;
        eprintln!("online css: chat: ready ({name})");
        return;
    }
    eprintln!("online css: chat: no usable slpCSS.dat or SlippiCSS_gui.dat, no chat");
}

/// Every part of the model under `joint` the draw reads is there (a pointer an unresolved extern left null would fault
/// in the draw: `setupArrayDesc` on a PObj's vertex list, the material and texture setup on its MObj / TObj): each
/// joint's DObjs have a material (MObjLoad copies its colours unchecked), every texture an image with its texels, every
/// PObj a vertex list and a display list. The static model only: the files' animations carry no externs.
unsafe fn model_whole(joint: *mut HSD_Joint) -> Result<(), &'static str> {
    if joint.is_null() {
        return Err("no joint");
    }
    // the joint tree's own pointers are relocations, never externs: a bounded walk all the same
    let mut stack = std::vec![joint];
    let mut seen = 0;
    while let Some(j) = stack.pop() {
        seen += 1;
        if seen > 4096 {
            return Err("joint tree too large");
        }
        let flags = (*j).flags;
        if flags & (melee_runtime::jobj::JOBJ_PTCL | melee_runtime::jobj::JOBJ_SPLINE) == 0 {
            let mut d = (*j).u.dobjdesc;
            while !d.is_null() {
                let m = (*d).mobjdesc;
                if m.is_null() || (*m).mat.is_null() {
                    return Err("a DObj without a material");
                }
                let mut t = (*m).texdesc;
                while !t.is_null() {
                    if (*t).imagedesc.is_null() || (*(*t).imagedesc).image_ptr.is_null() {
                        return Err("a texture without its image");
                    }
                    t = (*t).next;
                }
                let mut p = (*d).pobjdesc;
                while !p.is_null() {
                    if (*p).verts.is_null() || (*p).display.is_null() {
                        return Err("a PObj without its vertex or display list");
                    }
                    p = (*p).next;
                }
                d = (*d).next;
            }
        }
        if !(*j).next.is_null() {
            stack.push((*j).next);
        }
        if flags & melee_runtime::jobj::JOBJ_INSTANCE == 0 && !(*j).child.is_null() {
            stack.push((*j).child);
        }
    }
    Ok(())
}

/// End of `mnCharSel_Scene_OnFrame` on the online select (`UpdateOnlineCSS`): `port` is the select's pad, `request`
/// the scene request byte. The listeners start on the first frame the select is not leaving and then run every frame,
/// as the reference's listener objects do once made.
pub unsafe fn select_frame(port: usize, request: u8) {
    if SLPCSS.is_null() {
        return;
    }
    if !STARTED {
        if request != 0 {
            return;
        }
        STARTED = true;
    }
    PORT = port & 3;
    // UpdateChatNotifications: one bubble a frame
    if let Some((player, id)) = take_shown() {
        add_bubble(player, id);
    }
    // UpdateChat: a D-pad press opens the window while none is up
    if WINDOW.is_none() {
        if let Some(page) = chat_press(pad_trigger(), false) {
            open_window(page);
        }
    }
}

unsafe fn pad_trigger() -> u32 {
    // the CSS quick-vault drawer (MELEE_NUCLEUS_PROBE) owns this port while open: no quick chat from it
    if super::nucleus_drawer::port_busy(PORT) {
        return 0;
    }
    (*(core::ptr::addr_of_mut!(super::globals::HSD_PadCopyStatus) as *mut HSD_PadStatus).add(PORT)).trigger
}

unsafe fn sfx(id: i32) {
    super::mncharsel::ext::lbAudioAx_80024030(id);
}

/// The new-message sound, global as Slippi plays it (`Ground_801C53EC`: `lbAudioAx_800237A8(id, 127, 64)`).
unsafe fn sfx_message() {
    super::mncharsel::ext::lbAudioAx_800237A8(SFX_MESSAGE, 0x7F, 0x40);
}

unsafe fn own_can_add() -> bool {
    can_add_own(&ROWS, OWN, SHARED.with(|s| s.remote_players))
}

/// `CreateAndOpenChatWindow`: the window model at (-20, -16.5), drawn on link 1; its text comes on its first frame.
unsafe fn open_window(page: u32) {
    use super::mncharsel::ext;
    let jobj = ext::HSD_JObjLoadJoint((*SLPCSS).chat_window);
    if jobj.is_null() {
        return;
    }
    (*jobj).translate.x = -20.0;
    (*jobj).translate.y = -16.5;
    let gobj = ext::GObj_Create(4, 5, 0x80);
    ext::HSD_GObjObject_80390A70(gobj, melee_runtime::tu::gobj_native::HSD_GObj_JObjKind, jobj.cast());
    ext::GObj_SetupGXLink(gobj, Some(ext::HSD_GObj_JObjCallback), 1, 0x81);
    ext::HSD_GObj_SetupProc(gobj, Some(window_proc), 4);
    WINDOW = Some((Window::open(page), gobj, core::ptr::null_mut()));
    sfx(SFX_OPEN);
    eprintln!("online css: chat: window open ({})", PAGE_TITLES[dpad_index(page).unwrap_or(0)]);
}

/// `CloseChatWindow`: model hidden, text freed, the object freed (deferred: its own proc is running).
unsafe fn close_window(gobj: *mut HSD_GObj, text: *mut HSD_Text) {
    use super::mncharsel::ext;
    ext::HSD_JObjSetFlagsAll((*gobj).hsd_obj as *mut HSD_JObj, JOBJ_HIDDEN as u32);
    if !text.is_null() {
        melee_runtime::tu::sislib::HSD_SisLib_803A5CC4(text);
    }
    melee_runtime::tu::gobjplink::HSD_GObjFree(gobj);
    melee_runtime::tu::gobjproc::HSD_GObjProc_RemoveAllProcs(gobj);
    WINDOW = None;
}

unsafe extern "C" fn window_proc(gobj: *mut HSD_GObj) {
    let Some((mut w, g, text)) = WINDOW else { return };
    if g != gobj {
        return;
    }
    let act = w.step(chat_press(pad_trigger(), true), own_can_add());
    WINDOW = Some((w, g, text));
    match act {
        WinAct::Build => {
            (*gobj).render_priority = 0x80;
            let t = window_text(w.page);
            WINDOW = Some((w, g, t));
        }
        WinAct::Stay => {}
        WinAct::Close => {
            close_window(gobj, text);
            eprintln!("online css: chat: window closed");
        }
        WinAct::Blocked => {
            sfx(SFX_BLOCKED);
            eprintln!("online css: chat: send refused (this player's bubbles are full)");
        }
        WinAct::Send(id) => {
            SHARED.with(|s| s.outbox = id);
            close_window(gobj, text);
            melee_runtime::tu::axdriver::HSD_AudioSFXStartParam(SFX_MESSAGE, 127, 64, 0, 0);
            eprintln!("online css: chat: send {id:#04x}");
        }
    }
}

/// `CreateChatWindowText`: the page title (yellow connected, dim otherwise) and its four messages, this player's own.
unsafe fn window_text(page: u32) -> *mut HSD_Text {
    use melee_runtime::tu::hsd_3A64 as sis;
    let t = sis::HSD_SisLib_803A6754(0, 0);
    if t.is_null() {
        return t;
    }
    (*t).default_kerning = 1;
    (*t).default_alignment = 0;
    (*t).pos_z = 0.0;
    (*t).font_size.x = 0.1;
    (*t).font_size.y = 0.1;
    let connected = super::slippi_css::with(|o| o.conn) == super::slippi_css::CONN_SUCCESS;
    let title = if connected { GXColor { r: 255, g: 234, b: 47, a: 255 } } else { GXColor { r: 201, g: 195, b: 135, a: 255 } };
    let white = GXColor { r: 255, g: 255, b: 255, a: 255 };
    let (x, y) = (-300.0f32, 79.0f32);
    let pi = dpad_index(page).unwrap_or(0);
    let put = |s: &[u8], x: f32, y: f32, c: &GXColor| {
        let n = sis::HSD_SisLib_803A6B98_bytes(t, x, y, Some(s));
        sis::HSD_SisLib_803A7548(t, n, 0.45, 0.45);
        sis::HSD_SisLib_803A74F0(t, n, c);
    };
    put(&super::slippi_css::sis_text(PAGE_TITLES[pi]), x, y, &title);
    let mine = SHARED.with(|s| s.tables[s.local as usize & 3]);
    for i in 0..4 {
        let row = &mine[pi * 4 + i];
        let len = row.iter().position(|b| *b == 0).unwrap_or(MSG_LEN);
        // an empty message still takes its line (the encoder needs one character)
        let s: &[u8] = if len == 0 { b" " } else { &row[..len] };
        put(s, x + 15.0, y + 25.0 * (i as f32 + 2.0), &white);
    }
    t
}

/// `CreateAndAddChatMessage`: a bubble for `player`'s message `id` in the next free row, its sound, the counts.
unsafe fn add_bubble(player: u8, id: u8) {
    use super::mncharsel::ext;
    if OWN + OTHERS >= SLOTS as i32 {
        return;
    }
    let Some(row) = ROWS.take() else {
        // the console waits for a row; dropped here rather than holding the game
        eprintln!("online css: chat: no free row, message {id:#04x} dropped");
        return;
    };
    let desc = (*SLPCSS).chat_message;
    let jobj = ext::HSD_JObjLoadJoint((*desc).joint);
    if jobj.is_null() {
        ROWS.free(row);
        return;
    }
    (*jobj).translate.y = -(row as f32 * 3.2);
    super::gm_1601::gm_8016895C(jobj, desc, 0);
    ext::HSD_JObjReqAnimAll(jobj, 0.0);
    let gobj = ext::GObj_Create(4, 5, 0x80);
    // the row rides in the user data word, for the proc. The object's free calls a user-data destructor whenever user
    // data is set (GObj_RemoveUserData asserts one: with None the first bubble's free aborted), so it gets one that
    // does nothing: the proc lets the row go, and a select that leaves with a bubble up starts over at its next entry.
    ext::GObj_InitUserData(gobj, 4, Some(bubble_user_data_free), (row + 1) as *mut core::ffi::c_void);
    ext::HSD_GObjObject_80390A70(gobj, melee_runtime::tu::gobj_native::HSD_GObj_JObjKind, jobj.cast());
    ext::GObj_SetupGXLink(gobj, Some(ext::HSD_GObj_JObjCallback), 3, 0x81);
    ext::HSD_GObj_SetupProc(gobj, Some(bubble_proc), 4);
    let text = bubble_text(row, player, id);
    BUBBLES[row] = Some(Bubble { gobj, text, player, life: Life::default() });
    sfx_message();
    let local = SHARED.with(|s| s.local);
    if player == local {
        OWN += 1;
    } else {
        OTHERS += 1;
    }
    eprintln!("online css: chat: bubble row {row}: player {player} message {id:#04x}");
}

/// The bubble's user-data destructor (Slippi's `FreeChatMessage` frees its message record; here the word is the row,
/// which nothing owns).
unsafe extern "C" fn bubble_user_data_free(_row: *mut core::ffi::c_void) {}

/// `CreateChatMessageTextFromLocalSysText`: the bubble's text in the scene's world, hidden until the bubble is in,
/// on link 3 (the bubbles' own) while it is made.
unsafe fn bubble_text(row: usize, player: u8, id: u8) -> *mut HSD_Text {
    use melee_runtime::tu::sislib;
    let (name, msg) = SHARED.with(|s| {
        let p = player as usize & 3;
        let msg = slot_of(id).map(|k| s.tables[p][k]);
        (s.names[p], msg)
    });
    let msg_bytes = msg.map(|m| {
        let len = m.iter().position(|b| *b == 0).unwrap_or(MSG_LEN);
        m[..len].to_vec()
    });
    let sis_bytes = bubble_sis(&name, player, if id == ID_DISABLED { None } else { msg_bytes.as_deref() });
    SIS[row].fill(0);
    SIS[row][..sis_bytes.len()].copy_from_slice(&sis_bytes);
    let cam = sislib::HSD_SisLib_804D797C;
    if cam.is_null() {
        return core::ptr::null_mut();
    }
    // the text object's GObj takes the first canvas entry's link and priority: the bubbles' own while it is made
    let (link, prio) = ((*cam).xE, (*cam).xF);
    (*cam).xE = 3;
    (*cam).xF = 0x81;
    let t = sislib::HSD_SisLib_803A5ACC(0, 0, -29.5, -23.25 + row as f32 * 3.2, 5.0, 20.0, 20.0);
    (*cam).xE = link;
    (*cam).xF = prio;
    if t.is_null() {
        return t;
    }
    (*t).hidden = 1;
    (*t).x34.x = 0.04;
    (*t).x34.y = 0.04;
    sislib::HSD_SisLib_803A6368(t, 0);
    (*t).sis_buffer = SIS[row].as_mut_ptr();
    t
}

/// `UpdateNotificationMessage`: in (text shown at its end), up, out (text hidden, the hide animation), freed.
unsafe extern "C" fn bubble_proc(gobj: *mut HSD_GObj) {
    use super::mncharsel::ext;
    let row = ((*gobj).user_data as usize).wrapping_sub(1);
    let Some(b) = BUBBLES.get_mut(row).and_then(Option::as_mut) else { return };
    if b.gobj != gobj {
        return;
    }
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    ext::HSD_JObjAnimAll(jobj);
    match b.life.tick() {
        BubbleEv::None => {}
        BubbleEv::ShowText => {
            if !b.text.is_null() {
                (*b.text).hidden = 0;
            }
        }
        BubbleEv::Hide => {
            if !b.text.is_null() {
                (*b.text).hidden = 1;
            }
            super::gm_1601::gm_8016895C(jobj, (*SLPCSS).chat_message, 1);
            ext::HSD_JObjReqAnimAll(jobj, 0.0);
        }
        BubbleEv::Done => {
            // FreeChatMessage: the counts, the text, the row
            let local = SHARED.with(|s| s.local);
            if b.player == local {
                OWN -= 1;
            } else {
                OTHERS -= 1;
            }
            if !b.text.is_null() {
                melee_runtime::tu::sislib::HSD_SisLib_803A5CC4(b.text);
            }
            BUBBLES[row] = None;
            ROWS.free(row);
            melee_runtime::tu::gobjplink::HSD_GObjFree(gobj);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model with an extern-null pointer (SlippiCSS_gui.dat's `slp:` externs, unresolved) is refused before it is
    /// drawn; a whole one passes.
    #[test]
    fn a_model_with_a_null_vertex_list_or_texture_is_not_whole() {
        unsafe {
            let mut verts = HSD_VtxDescList::zeroed();
            let mut display = [0u8; 32];
            let mut texels = [0u8; 32];
            let mut image = HSD_ImageDesc::zeroed();
            image.image_ptr = texels.as_mut_ptr();
            let mut tex = _HSD_TObjDesc::zeroed();
            tex.imagedesc = &mut image;
            let mut colours = HSD_Material::zeroed();
            let mut mat = _HSD_MObjDesc::zeroed();
            mat.texdesc = &mut tex;
            mat.mat = &mut colours;
            let mut pobj = HSD_PObjDesc::zeroed();
            pobj.verts = &mut verts;
            pobj.display = display.as_mut_ptr();
            let mut dobj = HSD_DObjDesc::zeroed();
            dobj.mobjdesc = &mut mat;
            dobj.pobjdesc = &mut pobj;
            let mut child = HSD_Joint::zeroed();
            child.u.dobjdesc = &mut dobj;
            let mut root = HSD_Joint::zeroed();
            root.child = &mut child;
            assert_eq!(model_whole(&mut root), Ok(()));
            pobj.verts = core::ptr::null_mut();
            assert!(model_whole(&mut root).is_err(), "the bubble's PObj without its vertex list");
            pobj.verts = &mut verts;
            image.image_ptr = core::ptr::null_mut();
            assert!(model_whole(&mut root).is_err(), "a texture without its texels");
            image.image_ptr = texels.as_mut_ptr();
            dobj.mobjdesc = core::ptr::null_mut();
            assert!(model_whole(&mut root).is_err(), "a DObj without its material");
            dobj.mobjdesc = &mut mat;
            mat.mat = core::ptr::null_mut();
            assert!(model_whole(&mut root).is_err(), "a material without its colours");
            mat.mat = &mut colours;
            // a sibling's model is walked too
            root.child = core::ptr::null_mut();
            root.next = &mut child;
            assert_eq!(model_whole(&mut root), Ok(()));
            pobj.display = core::ptr::null_mut();
            assert!(model_whole(&mut root).is_err());
            assert!(model_whole(core::ptr::null_mut()).is_err());
        }
    }

    #[test]
    fn ids_pair_a_page_and_a_message() {
        // Slippi Dolphin's allowed list: every page x message pair, and the disabled answer
        let allowed = [136u8, 129, 130, 132, 34, 40, 33, 36, 72, 66, 68, 65, 24, 18, 20, 17, ID_DISABLED];
        for id in 0..=255u8 {
            assert_eq!(valid_id(id), allowed.contains(&id), "{id:#x}");
        }
        assert_eq!(slot_of(0x88), Some(0), "Up, Up: the first message");
        assert_eq!(slot_of(0x81), Some(1), "Up, Left");
        assert_eq!(slot_of(0x14), Some(7), "Left, Down");
        assert_eq!(slot_of(0x44), Some(15), "Down, Down: the last");
        assert_eq!(slot_of(ID_DISABLED), None);
    }

    #[test]
    fn press_order_and_b_only_in_the_window() {
        assert_eq!(chat_press(UP | DOWN, false), Some(UP));
        assert_eq!(chat_press(LEFT | RIGHT, false), Some(LEFT));
        assert_eq!(chat_press(B, false), None, "B does not open the window");
        assert_eq!(chat_press(B, true), Some(B));
        assert_eq!(chat_press(B | DOWN, true), Some(DOWN), "the D-pad first");
        assert_eq!(chat_press(HSD_PAD_A as u32, true), None);
    }

    #[test]
    fn window_builds_then_sends_at_once() {
        let mut w = Window::open(LEFT);
        assert_eq!(w.step(Some(UP), true), WinAct::Build, "the first frame only draws");
        assert_eq!(w.step(Some(RIGHT), true), WinAct::Send(0x12), "Left page, Right message");
    }

    #[test]
    fn window_closes_after_150_idle_frames_or_on_b() {
        let mut w = Window::open(UP);
        assert_eq!(w.step(None, true), WinAct::Build);
        for f in 1..WINDOW_FRAMES {
            assert_eq!(w.step(None, true), WinAct::Stay, "frame {f}");
        }
        assert_eq!(w.step(None, true), WinAct::Close);
        let mut w = Window::open(UP);
        w.step(None, true);
        assert_eq!(w.step(Some(B), true), WinAct::Close);
    }

    #[test]
    fn a_refused_send_waits_12_frames() {
        let mut w = Window::open(DOWN);
        w.step(None, true);
        assert_eq!(w.step(Some(UP), false), WinAct::Blocked);
        // the gap: presses inside it are not read
        for _ in 1..SEND_GAP {
            assert_eq!(w.step(Some(UP), true), WinAct::Stay);
        }
        assert_eq!(w.step(Some(UP), true), WinAct::Send(0x48));
    }

    #[test]
    fn rows_fill_down_and_restart_at_the_top_only_from_the_bottom() {
        let mut r = Slots::default();
        assert_eq!((r.take(), r.take(), r.take()), (Some(0), Some(1), Some(2)));
        r.free(0);
        assert_eq!(r.take(), Some(3), "a freed top row waits for the stack to reach the bottom");
        r.free(1);
        r.free(2);
        r.free(3);
        assert_eq!(r.last, -1, "empty: back to the top");
        assert_eq!(r.take(), Some(0));
        let mut r = Slots::default();
        for i in 0..SLOTS {
            assert_eq!(r.take(), Some(i));
        }
        assert_eq!(r.take(), None, "all ten up");
        r.free(4);
        assert_eq!(r.take(), Some(4), "from the bottom: the first free row");
        let mut r = Slots::default();
        r.take();
        r.take();
        r.used[2] = true;
        assert_eq!(r.take(), None, "the next row taken: none (the console's wait)");
    }

    #[test]
    fn a_bubble_lives_21_191_21_frames() {
        let mut l = Life::default();
        let mut evs = Vec::new();
        for f in 1..=300 {
            match l.tick() {
                BubbleEv::None => {}
                e => evs.push((f, e)),
            }
            if evs.last().is_some_and(|e| e.1 == BubbleEv::Done) {
                break;
            }
        }
        assert_eq!(evs, vec![(21, BubbleEv::ShowText), (192, BubbleEv::Hide), (213, BubbleEv::Done)]);
    }

    #[test]
    fn own_bubbles_are_capped() {
        let r = Slots::default();
        assert!(can_add_own(&r, 3, 1));
        assert!(!can_add_own(&r, 4, 1));
        assert!(!can_add_own(&r, 2, 2), "more than one opponent: half");
        let full = Slots { used: [true; SLOTS], last: 9 };
        assert!(!can_add_own(&full, 0, 1));
    }

    #[test]
    fn messages_become_game_text() {
        let t = message_table(&[]);
        assert_eq!(&t[0][..4], b"ggs\0");
        // "let's ..." : the apostrophe is the fullwidth pair; padding to 51
        assert_eq!(&t[14][..6], &[b'l', b'e', b't', 0x81, 0x66, b's']);
        assert_eq!(t[14][MSG_LEN - 1], 0);
        // a list that is not 16 long is not used
        let short: Vec<String> = vec!["hi".into(); 15];
        assert_eq!(message_table(&short), t);
        let mut own: Vec<String> = DEFAULT_MESSAGES.iter().map(|s| s.to_string()).collect();
        own[3] = "gl hf!".into();
        let o = message_table(&own);
        assert_eq!(&o[3][..7], &[b'g', b'l', b' ', b'h', b'f', 0x81, 0x49]);
        // 25 characters at most, the terminator kept with the wide ones
        let mut b = [0u8; MSG_LEN];
        game_text(&"!".repeat(40), 25, &mut b);
        assert_eq!(b.iter().filter(|x| **x == 0x49).count(), 25);
        assert_eq!(b[50], 0);
        game_text("\u{3042}x\u{263A}", 25, &mut b);
        assert_eq!(&b[..5], &[0x82, 0xA0, b'x', b' ', 0]);
    }

    #[test]
    fn bubble_string_layout() {
        let s = bubble_sis(b"Bob", 1, Some(b"gg"));
        assert_eq!(&s[..6], &[SIS_LEFT, SIS_KERN, SIS_COLOR, 59, 189, 255]);
        // B o b : (4 glyphs), space, white, g g, terminator
        assert_eq!(s.len(), 6 + 8 + 1 + 4 + 4 + 1);
        assert_eq!(s[14], SIS_SPACE);
        assert_eq!(&s[15..19], &[SIS_COLOR, 255, 255, 255]);
        assert!(s[6..14].chunks(2).all(|g| g[0] == 0x20 || g[0] == 0x21), "glyph codes");
        assert_eq!(*s.last().unwrap(), 0);
        let d = bubble_sis(b"Bob", 0, None);
        assert_eq!(&d[2..6], &[SIS_COLOR, 0, 178, 2], "the disabled line is green");
        // a space and an unknown character are SIS spaces
        let u = bubble_sis(b"", 0, Some(&[b'a', b' ', 0x88, 0x9F]));
        assert_eq!(&u[u.len() - 3..], &[SIS_SPACE, SIS_SPACE, 0]);
        let long = bubble_sis(&[b'a'; 300], 0, Some(&[b'b'; 300]));
        assert_eq!(long.len(), BUBBLE_SIS);
    }

    /// The tests that use the process's one host cell run one at a time.
    static CELL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_session_queue() {
        let _g = CELL.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!push_shown(0, 0x99), "not a D-pad pair");
        assert!(!push_shown(4, 0x88), "no such player");
        while take_shown().is_some() {}
        for i in 0..(INBOX + 2) {
            assert!(push_shown((i % 2) as u8, 0x88));
        }
        let mut n = 0;
        while take_shown().is_some() {
            n += 1;
        }
        assert_eq!(n, INBOX, "full: the oldest went");
        SHARED.with(|s| s.outbox = 0x21);
        assert_eq!(take_send(), Some(0x21));
        assert_eq!(take_send(), None);
    }

    #[test]
    fn the_link_sets_the_tables_by_index() {
        let _g = CELL.lock().unwrap_or_else(|e| e.into_inner());
        let own: Vec<String> = (0..16).map(|i| format!("m{i}")).collect();
        set_own_messages(&own);
        set_link(1, 0, "Me", "You", &[]);
        let s = SHARED.with(|s| *s);
        assert_eq!(&s.tables[1][0][..3], b"m0\0", "this player's own at their index");
        assert_eq!(&s.tables[0][0][..4], b"ggs\0", "the opponent sent none: the defaults");
        assert_eq!(&s.names[0][..4], b"You\0");
        assert_eq!((s.local, s.remote_players), (1, 1));
        set_own_messages(&[]);
    }
}
