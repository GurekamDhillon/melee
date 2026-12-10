//! The in-scene set-flow screens' look values in ONE file the running game re-reads when it changes (owner, Dec 9:
//! every colour, size, offset, stamp angle, glow and font value lives here, for the live polish pass).
//!
//! `MELEE_SETFLOW_LOOK=<path>` names the file (else none: the defaults below). The file is `key = value` lines, `#`
//! comments; colours are `RRGGBBAA` hex, the rest numbers. Unknown keys are reported once and ignored. The layer
//! looks at the file's modified time every [`POLL_TICKS`] ticks and re-reads it on a change; the screens re-raster
//! at once. `tune::template()` is the full list with the defaults (`rust/melee/src/setflow/look.ini` is a copy).
//!
//! Units: EFB units (the 640x480 frame the select scenes lay out on; 1 unit = 3 pixels at 1080p and 1440p, 2 at
//! 720p). Positions measured from the online select's door 0 (`compose.py`'s 1920x1440 capture / 3).

use std::path::PathBuf;
use std::time::SystemTime;

/// Ticks between looks at the file's time.
pub const POLL_TICKS: u32 = 15;

macro_rules! look {
    ($($name:ident: $t:ident = $v:expr, $doc:literal;)*) => {
        /// The look values (see the module).
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Look { $( #[doc = $doc] pub $name: look!(@ty $t), )* }
        impl Default for Look {
            fn default() -> Self { Look { $( $name: $v, )* } }
        }
        impl Look {
            /// Set one key from its text; false: no such key or a bad value.
            pub fn set(&mut self, k: &str, v: &str) -> bool {
                match k {
                    $( stringify!($name) => match look!(@parse $t, v) { Some(x) => { self.$name = x; true } None => false }, )*
                    _ => false,
                }
            }
            /// Every key with its value, as the file writes it.
            pub fn lines(&self) -> String {
                let mut s = String::new();
                $( s.push_str(&format!("# {}\n{} = {}\n", $doc, stringify!($name), look!(@fmt $t, self.$name))); )*
                s
            }
        }
    };
    (@ty f) => { f32 };
    (@ty c) => { u32 };
    (@parse f, $v:expr) => { $v.trim().parse::<f32>().ok().filter(|x| x.is_finite()) };
    // RRGGBBAA: exactly eight hex digits (a six-digit colour would be read with alpha 0: invisible; agy rv56 #5)
    (@parse c, $v:expr) => { Some($v.trim().trim_start_matches("0x")).filter(|h| h.len() == 8).and_then(|h| u32::from_str_radix(h, 16).ok()) };
    (@fmt f, $v:expr) => { format!("{}", $v) };
    (@fmt c, $v:expr) => { format!("{:08X}", $v) };
}

look! {
    // ---- text (the disc's Sis font, as signed distances)
    space_em: f = 0.38, "a space's advance, in ems";
    track_em: f = 0.0, "extra advance between glyphs, in ems";
    italic: f = 0.22, "the heavy italic's shear (x per y)";
    bold: f = 0.6, "the heavy words' extra weight (EFB units at a 32-unit em; scales with the size)";
    // ---- door 0 (the online select's own door: joint 0x29 is its top-left)
    door_joint: f = 41.0, "the door's anchor joint (0x29)";
    door_dx: f = -1.9, "the door's left from its joint";
    door_dy: f = -2.5, "the door's top from its joint";
    door_w: f = 161.0, "the door's width";
    door_h: f = 191.3, "the door's height";
    csp_x: f = 6.3, "the portrait window's left in the door";
    csp_y: f = 5.0, "the portrait window's top in the door";
    csp_w: f = 150.7, "the portrait window's width";
    csp_h: f = 178.3, "the portrait window's height";
    tag_x: f = 22.3, "the name-tag plate's left in the door";
    tag_y: f = 146.7, "the name-tag plate's top in the door";
    tag_w: f = 115.0, "the name-tag plate's width";
    tag_h: f = 21.0, "the name-tag plate's height";
    door1_dx: f = 172.33, "door 1 (the opponent's) right of door 0";
    // ---- lock-in B: the door stamp
    ask_tint: c = 0xFFBE2848, "my door's gold light while LOCK IN? is up (alpha: strength)";
    locked_tint: c = 0xFFFFE62E, "my door's flash once LOCKED IN";
    stamp_size: f = 24.0, "the stamp's em (LOCK IN? / LOCKED IN / WINNER)";
    stamp_angle: f = 10.0, "the stamp's tilt, degrees (counter-clockwise)";
    stamp_x: f = 0.0, "the stamp's nudge right of centred on the portrait window";
    stamp_y: f = 20.0, "the stamp's top in the door";
    stamp_top: c = 0xFFDC3CFF, "LOCK IN? / WINNER fill, top";
    stamp_bottom: c = 0xB39A2AFF, "LOCK IN? / WINNER fill, bottom";
    stamp_locked_top: c = 0xFFFFFFFF, "LOCKED IN fill, top";
    stamp_locked_bottom: c = 0xB3B3B3FF, "LOCKED IN fill, bottom";
    stamp_outline: c = 0x000000FF, "the stamp's outline";
    stamp_outline_w: f = 2.3, "the stamp's outline width";
    pending_alpha: f = 0.5, "a pending LOCKED IN (sent, not answered): the stamp's opacity";
    opp_stamp_size: f = 20.0, "the opponent's LOCKED IN stamp's em";
    opp_stamp_dy: f = 8.0, "the opponent's LOCKED IN stamp below the stamp top";
    // ---- the tag row's buttons ((A) Yes (B) No)
    tagrow_widen: f = 40.0, "the asking tag row's extra width over the plate";
    tag_fill: c = 0x121014FF, "the tag plate's fill";
    tag_edge: c = 0xC8C8D2FF, "the tag plate's edge";
    tag_edge_w: f = 1.7, "the tag plate's edge width";
    tag_text: c = 0xFFFFFFFF, "the tag plate's word";
    tag_text_size: f = 16.0, "the tag plate's word em";
    button_a: c = 0x14AA5AFF, "the A button's colour";
    button_b: c = 0xD22828FF, "the B button's colour";
    button_r: f = 8.5, "a button's radius";
    // ---- door 1 (the opponent's, our own drawing)
    door1_fill: c = 0x14285AFF, "door 1's ground";
    door1_edge: c = 0x5A78C8FF, "door 1's frame";
    door1_edge_w: f = 3.0, "door 1's frame width";
    p2_color: c = 0x2850BEFF, "door 1's P2 mark";
    p2_size: f = 40.0, "door 1's P2 mark em";
    // ---- the READY TO FIGHT banner, re-skinned (strike board's turn, the set over)
    ribbon_mid: c = 0x96120AEB, "the ribbon's middle";
    ribbon_edge: c = 0x3C080AEB, "the ribbon's edges";
    ribbon_gold: c = 0xFFC828FF, "the ribbon's gold lines";
    ribbon_dark: c = 0x5A0A00FF, "the ribbon's dark lines";
    ribbon_word_top: c = 0xFFF596FF, "the ribbon's word, top";
    ribbon_word_bottom: c = 0xFF8C00FF, "the ribbon's word, bottom";
    ribbon_word_size: f = 32.0, "the ribbon's word em";
    ribbon_sub_size: f = 16.0, "the ribbon's count and clock em";
    // ---- the strike board
    board_dim: c = 0x060A1AB0, "the board's ground over the stage select";
    board_ribbon_y: f = 66.7, "the turn ribbon's top";
    board_ribbon_h: f = 46.7, "the turn ribbon's height";
    tile_w: f = 90.0, "a stage tile's width";
    tile_h: f = 73.3, "a stage tile's height";
    tile_gap: f = 8.7, "between tiles";
    tile_y: f = 156.7, "the tiles' top";
    tile_frame: c = 0x969BAAFF, "a tile's frame";
    tile_hover: c = 0xFFD228FF, "the hovered tile's frame";
    tile_frame_w: f = 1.7, "a tile's frame width";
    tile_hover_w: f = 2.7, "the hovered tile's frame width";
    board_ask_size: f = 18.0, "the board's LOCK IN? stamp's em, over the asked tile";
    struck_dark: f = 0.45, "a struck tile's darkening";
    me_color: c = 0xC81E1EFF, "my name's plate on a struck tile (P1 red)";
    opp_color: c = 0x285ADCFF, "the opponent's name's plate on a struck tile (P2 blue)";
    struck_name_size: f = 11.0, "the striker's name em";
    stage_name_y: f = 256.7, "the hovered stage's name plate's top";
    stage_name_scale: f = 0.667, "the name plate's EFB units per disc texel";
    prompt_y: f = 330.0, "the (A) prompt's top";
    prompt_size: f = 15.0, "the (A) prompt's em";
    // ---- the tiny plate (GAME n, a-b)
    plate_ground: c = 0x000000FF, "the intro's ground";
    plate_word_size: f = 50.0, "GAME n's em";
    plate_word_top: c = 0x1E1E22FF, "GAME n's fill, top";
    plate_word_bottom: c = 0x000000FF, "GAME n's fill, bottom";
    plate_word_outline: c = 0xFFFFFFFF, "GAME n's outline";
    plate_word_outline_w: f = 1.4, "GAME n's outline width";
    badge_r: f = 30.7, "the score badge's radius";
    badge_fill: c = 0x1A223AFF, "the badge's fill";
    badge_edge: c = 0x788296FF, "the badge's edge";
    badge_edge_w: f = 2.7, "the badge's edge width";
    badge_text: c = 0xC8CDD7FF, "the badge's score";
    badge_text_size: f = 21.0, "the badge's score em";
    plate_gap: f = 10.0, "between GAME n and the badge";
    plate_y: f = 203.3, "the plate's top";
    counting_size: f = 14.0, "COUNTING GAME n… em";
    counting_color: c = 0xC8CDD7FF, "COUNTING GAME n…'s colour";
    // ---- the set over
    over_ribbon_y: f = 186.7, "the winner ribbon's top";
    over_ribbon_h: f = 50.0, "the winner ribbon's height";
    winner_tint: c = 0xFFE6782E, "the winner's door light";
    loser_dim: f = 0.45, "the loser's door darkening";
    over_prompt_x: f = 393.3, "the (A) Continue prompt's left";
    over_prompt_y: f = 403.3, "the (A) Continue prompt's top";
}

/// The template file: every key with its default.
pub fn template() -> String {
    format!("# setflow look (MELEE_SETFLOW_LOOK): re-read by the running game when saved\n{}", Look::default().lines())
}

/// Parse a file's text over the defaults; the keys it did not know.
pub fn parse(text: &str) -> (Look, Vec<String>) {
    let mut l = Look::default();
    let mut bad = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            bad.push(line.to_string());
            continue;
        };
        if !l.set(k.trim(), v) {
            bad.push(k.trim().to_string());
        }
    }
    (l, bad)
}

/// The file and its last read.
pub struct Tuner {
    path: Option<PathBuf>,
    stamp: Option<SystemTime>,
    ticks: u32,
    pub look: Look,
    /// Bumped on every (re-)read: the screens re-raster.
    pub version: u32,
}

impl Tuner {
    pub fn from_env() -> Tuner {
        let path = std::env::var_os("MELEE_SETFLOW_LOOK").map(PathBuf::from);
        let mut t = Tuner { path, stamp: None, ticks: 0, look: Look::default(), version: 0 };
        t.reload(true);
        t
    }

    /// Once a tick: the file's time every [`POLL_TICKS`] ticks; true when it was re-read.
    pub fn poll(&mut self) -> bool {
        self.ticks += 1;
        if self.ticks < POLL_TICKS {
            return false;
        }
        self.ticks = 0;
        self.reload(false)
    }

    fn reload(&mut self, first: bool) -> bool {
        let Some(p) = &self.path else { return false };
        let m = std::fs::metadata(p).and_then(|m| m.modified()).ok();
        if m.is_none() || (m == self.stamp && !first) {
            if first && m.is_none() {
                eprintln!("setflow: look file {} not found: the defaults", p.display());
            }
            return false;
        }
        // the time is taken only once the text was read (a save caught mid-write is read at the next poll; agy rv56 #5)
        let Ok(text) = std::fs::read_to_string(p) else { return false };
        self.stamp = m;
        let (l, bad) = parse(&text);
        if !bad.is_empty() {
            eprintln!("setflow: look file: unknown or bad keys: {}", bad.join(", "));
        }
        self.look = l;
        self.version = self.version.wrapping_add(1);
        eprintln!("setflow: look file {} read (version {})", p.display(), self.version);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_round_trips() {
        let (l, bad) = parse(&template());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(l, Look::default());
    }

    #[test]
    fn keys_set_and_unknown_reported() {
        let (l, bad) = parse("stamp_angle = 7.5\nstamp_top = 11223344  # a comment\nnope = 1\n# c\n");
        assert_eq!(l.stamp_angle, 7.5);
        assert_eq!(l.stamp_top, 0x11223344);
        assert_eq!(bad, vec!["nope".to_string()]);
        let (_, bad) = parse("stamp_top = FF0000\n");
        assert_eq!(bad, vec!["stamp_top".to_string()], "six digits: refused, not alpha 0");
    }

    /// `cargo test -p melee write_look_template -- --ignored`: rewrites look.ini from the template.
    #[test]
    #[ignore]
    fn write_look_template() {
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/setflow/look.ini"), template()).unwrap();
    }

    /// The committed copy is the template (a key added without updating look.ini fails here).
    #[test]
    fn committed_copy_is_current() {
        let committed = include_str!("look.ini");
        assert_eq!(committed.replace("\r\n", "\n"), template(), "regenerate rust/melee/src/setflow/look.ini from tune::template()");
    }
}
