//! The set cards (set-flow screens plan, Task 11): the set intro card and the set-over card. Both are opaque and
//! full-frame: they cover whatever scene is under them (the sequence that picks the card is Task 12's). Laid out on the
//! 4:3 band from mockups 06 and 07 (menu/pipeline/setflow/setflow.py `set_card`, authored at 1280x720 with the band at
//! x 160..1120: band = (css - 160) * 2/3 in x, css * 2/3 in y).
//!
//! The intro card: both portraits, the big score (it ticks in with `Motion::ScoreTick` when Counting turns to Score),
//! the game number, the kind's status line and the game list (each game's stage from `SetLog.games`, "if needed" for
//! games not played). The over card names a winner only on the site's count (`won`); before that the score is a
//! spinner with WAITING FOR RESULT: it never projects a result. Nothing here reads input or writes a request: A on the
//! over card is today's set-over panel's (`slippi_css::ranked_inputs` writes `LREQ_DONE`).

use super::board::{art, flat_frame, ground, key_cap, measure, plate, text, with_alpha, word_plate};
use super::look::{self, LINE, LIVE, ME, ME_FACE, MUTED, RULE, SHEAR, STEEL, TEXT, TEXT2, THEM};
use super::motion::{self, Motion};
use melee_gx::ui::{self as gu, Atlas};
use melee_modes::tu::setflow_strings::{fill, s, S};
use melee_modes::tu::setflow_view::{fit_name, Card, CardKind, Strip};
use melee_modes::tu::slippi_css::{OverNote, OverWord, Text};
use melee_modes::tu::slippi_proc::{fighter_name, stage_name};
use melee_modhost::ui::cmd::{Batch, Pen, ALIGN_CENTER, ALIGN_LEFT, ALIGN_RIGHT, TEXT_BROADCAST, TEXT_TAG};

/// Everything a card draws this frame (the layer builds it each tick).
#[derive(Clone, Copy, Debug)]
pub struct CardData {
    pub card: Card,
    /// The event, best-of and the two names (the score strip's; `opp` is `opp_name`).
    pub strip: Strip,
    /// The fighters declared, by external id: `[me, opponent]`.
    pub chars: [Option<u8>; 2],
    /// The flow has a strike board (the guided set: the loser picks next).
    pub board: bool,
    /// Frames since the score turned counted (Counting to Score), for the tick; `u16::MAX`: no tick.
    pub tick: u16,
    /// Logic ticks the card has shown (the dots, the spinner).
    pub frame: u32,
    /// The site's word and the set's problem on the set-over card (`Ladder.word` / `Ladder.note`).
    pub word: OverWord,
    pub note: OverNote,
    /// The intro card as the tiny plate (the live set flow); false: the full card (`MELEE_SETFLOW_BIG_CARD=1` demos).
    pub tiny: bool,
}

/// What the set-over card says in the score's place and on its line (pure, tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverLine {
    /// The site counted the set: its score, and `{name} WINS` for the winner (`true`: me).
    Wins(bool),
    /// Counted with no winner given: the counted score alone.
    Counted,
    /// A final word that is not a count (under review, not counted): the word, no score, no spinner.
    Final(S),
    /// The site has not given a final word: the spinner and WAITING FOR RESULT.
    Wait,
}

/// The set-over card's line: only `Pending` waits; a final word never shows the spinner.
pub fn over_line(won: Option<bool>, word: OverWord) -> OverLine {
    match (word, won) {
        (OverWord::Counted, Some(w)) => OverLine::Wins(w),
        (OverWord::Counted, None) => OverLine::Counted,
        (OverWord::Review, _) => OverLine::Final(S::SetUnderReview),
        (OverWord::NotCounted, _) => OverLine::Final(S::NotCounted),
        (OverWord::Pending, _) => OverLine::Wait,
    }
}

/// The set's problem under the line (today's panel's third line), if any.
pub fn note_line(note: OverNote) -> Option<S> {
    match note {
        OverNote::None => None,
        OverNote::Forfeited => Some(S::SetForfeited),
        OverNote::SavedLater => Some(S::ResultSavedLater),
        OverNote::Refused => Some(S::ResultRefused),
    }
}

/// The port `CharacterKind` of an external fighter id: `fighter_art` is keyed by it (agy #3).
pub fn portrait_ck(ext: u8) -> i32 {
    melee_engine::mex_host::ExtToPortCKind(ext as i32)
}

/// The intro card's status line for its kind (pure, tested): Counting and Waiting are templated, Review is its
/// line, Score and Launch show the score alone.
pub fn status_line(kind: CardKind, game_no: u8, opp: &str) -> Option<Text<48>> {
    match kind {
        CardKind::Counting => Some(fill(S::CountingGame, &game_no.to_string())),
        CardKind::Waiting => Some(fill(S::WaitingFor, opp)),
        CardKind::Review => Some(s(S::SetUnderReview).into()),
        CardKind::Score | CardKind::Launch => None,
    }
}

/// The keys a card names (pure, tested): the over card's A CONTINUE (the set-over panel's A, `ranked_inputs`); the
/// intro card names none.
pub fn over_keys(card: &Card) -> Option<(&'static str, S)> {
    match card {
        Card::Over { .. } => Some(("A", S::Continue)),
        _ => None,
    }
}

// ---- the layout (band units) ------------------------------------------------------------------------------------

/// The portraits (`disc`: 300 x 380 at 176 from the window's side, top 120).
const PORT_Y: f32 = 80.0;
const PORT_W: f32 = 200.0;
const PORT_H: f32 = 253.3;
const PORT_X: [f32; 2] = [10.7, 429.3];
/// The big score's digit centres (`.bigsc`, gap 170) and its type (230px).
const DIGIT_X: [f32; 2] = [249.0, 413.0];
const DIGIT_SIZE: f32 = 128.0;
const DIGIT_Y: f32 = 122.0;
/// The win / status line (`.winline`: top 438).
const LINE_Y: f32 = 292.0;
/// The name plates (`.tags`: top 520, 44px).
const TAG_Y: f32 = 346.7;
/// The game list (`.games`: the bottom 64px).
const GAMES_Y: f32 = 437.3;

/// Two letters for a portrait with no disc art: the fighter's initials, else the player's name.
fn letters(ext: Option<u8>, name: &str) -> String {
    let n = ext.map(fighter_name).filter(|n| *n != "?").unwrap_or(name);
    let mut it = n.split_whitespace().filter_map(|w| w.chars().next());
    let a = it.next().unwrap_or('?');
    let b = it.next().or_else(|| n.chars().nth(1)).unwrap_or('?');
    format!("{a}{b}").to_uppercase()
}

/// The two sides (`.side.w` / `.side.l`): my side warm from the left, theirs cool from the right, cut on a slant.
fn sides(b: &mut Batch, p: &Pen, a: &Atlas) {
    let (y0, h) = (0.0, GAMES_Y);
    // mine: clip-path (0 0, 100% 0, 80% 100%, 0 100%): the right edge 302.9 at the top, 221 at the bottom
    let (x0, bot, top) = (-720.0, 221.0, 302.9);
    let sh = (top - bot) / h;
    b.rect(p, a, x0, y0, bot - x0, h, 0x121418FF, sh);
    // linear-gradient(100deg, orange .30 -> .04 at 70%): nested slabs ending at the slant, densest at the window's left
    let wl = look::window_x(1920.0, 1080.0).0;
    let n = 10;
    for k in 0..n {
        // the slabs' left sides crowd to the window's left: the wash fades fast, as the 70% stop
        let u = k as f32 / n as f32;
        let xl = wl + (bot - wl) * u * u;
        b.rect(p, a, xl, y0, bot - xl, h, with_alpha(ME, 0x07), sh);
    }
    // theirs: clip-path (20% 0, 100% 0, 100% 100%, 0 100%): the left edge 419 at the top, 337 at the bottom
    let (lb, lt, x1) = (337.0, 419.0, 1360.0);
    let sh = (lt - lb) / h;
    b.rect(p, a, lb, y0, x1 - lb, h, 0x101317FF, sh);
    let wr = look::window_x(1920.0, 1080.0).1;
    for k in 0..6 {
        let xl = lb + (wr - lb) * (0.3 + 0.1 * k as f32);
        b.rect(p, a, xl, y0, x1 - xl, h, with_alpha(0x1A1E24FF, 0x40), 0.0);
    }
}

/// The cut between the sides (`.bigcut`: 7px, skewX(-14deg), an orange glow).
fn cut(b: &mut Batch, p: &Pen, a: &Atlas) {
    let (y, h, w) = (-48.0, 432.0, 4.7);
    let x = 320.0 - w * 0.5;
    b.shape(p, gu::SHAPE_GLOW, x - 2.0, y + 40.0, w + 4.0, h - 40.0, 2.0, 0.0, 16.0, with_alpha(ME, 0x80), 0);
    plate(b, p, a, x, y, w, h, ME);
}

/// A portrait: the disc's CSS portrait, else the flat DISC ART frame; dimmed for the set's loser.
fn portrait(b: &mut Batch, p: &Pen, a: &mut Atlas, cache: &mut super::ArtCache, k: usize, ext: Option<u8>, name: &str, dim: bool) {
    let (x, y, w, h) = (PORT_X[k], PORT_Y, PORT_W, PORT_H);
    match ext.and_then(|e| cache.fighter(a, e)) {
        Some(r) => art(b, p, r, x, y, w, h, false, if dim { 0x5A5A5AFF } else { 0xFFFFFFFF }),
        None => {
            cache.note_fallback(k, ext);
            flat_frame(b, p, a, x, y, w, h, &letters(ext, name), dim)
        }
    }
}

/// How a digit of the big score looks (`.bigsc .m` / `.t` / `.z`).
#[derive(Clone, Copy, PartialEq)]
enum Digit {
    /// Solid, with the orange glow and the coral shadow (mine, leading or winning).
    Lead,
    /// Solid, with the steel shadow.
    Solid,
    /// Hollow (the set's loser).
    Hollow,
}

fn digit(b: &mut Batch, p: &Pen, a: &Atlas, k: usize, v: u8, look_: Digit, e: f32) {
    let sc = 1.0 + (1.0 - e) * 0.3;
    let size = DIGIT_SIZE * sc;
    let x = DIGIT_X[k];
    let y = DIGIT_Y - (size - DIGIT_SIZE) * 0.5;
    let al = (90.0 + 165.0 * e) as u32;
    let t = v.to_string();
    let w = measure(a, TEXT_BROADCAST, size, &t);
    match look_ {
        Digit::Lead | Digit::Solid => {
            if look_ == Digit::Lead && k == 0 {
                b.shape(p, gu::SHAPE_GLOW, x - w * 0.5, y + size * 0.2, w, size * 0.62, 8.0, 0.0, 30.0, with_alpha(ME, al * 0xA0 / 255), 0);
            }
            let sh = if look_ == Digit::Lead && k == 0 { ME_FACE } else { 0x4A5262FF };
            text(b, p, a, x, y + 5.3, TEXT_BROADCAST, size, with_alpha(sh, al), ALIGN_CENTER, 0.0, &t);
            text(b, p, a, x, y, TEXT_BROADCAST, size, with_alpha(TEXT, al), ALIGN_CENTER, 0.0, &t);
        }
        Digit::Hollow => {
            let mut q = *p;
            q.outline = (1.7, with_alpha(0xE9EDF5FF, 0x73 * al / 255));
            text(b, &q, a, x, y, TEXT_BROADCAST, size, 0x0F1216FF, ALIGN_CENTER, 0.0, &t);
        }
    }
}

/// The spinner in the score's place while the site has not counted the set.
fn spinner(b: &mut Batch, p: &Pen, a: &Atlas, cx: f32, cy: f32, frame: u32) {
    let n = 10;
    let lead = (frame / 4) as usize % n;
    for i in 0..n {
        let ang = i as f32 / n as f32 * std::f32::consts::TAU;
        let (px, py) = (cx + ang.cos() * 26.0, cy + ang.sin() * 26.0);
        let age = (lead + n - i) % n;
        let al = 0xFF - (age as u32 * 0xD0 / n as u32);
        let mut q = *p;
        q.rot = ang;
        q.piv = [px, py];
        b.rect(&q, a, px - 5.0, py - 2.0, 10.0, 4.0, with_alpha(if age == 0 { ME } else { TEXT }, al), 0.0);
    }
}

/// A word plate centred on x (`pl` sized as the mockups').
fn centred_plate(b: &mut Batch, p: &Pen, a: &Atlas, y: f32, size: f32, pad: f32, bg: u32, fg: u32, word: &str) -> f32 {
    let w = measure(a, TEXT_BROADCAST, size, word) + pad * 2.0;
    word_plate(b, p, a, 320.0 - w * 0.5, y, size, pad, bg, fg, word);
    w
}

/// Three fading dots after a status line (the wait).
fn dots(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, c: u32, frame: u32) {
    let lead = (frame / 12) % 3;
    for k in 0..3u32 {
        let al = match (k + 3 - lead) % 3 {
            0 => 0xFF,
            1 => 0xA6,
            _ => 0x59,
        };
        b.rect(p, a, x + k as f32 * 6.0, y, 4.0, 4.0, with_alpha(c, al), SHEAR);
    }
}

/// The name plates (`.tags`: 44px) with YOU / OPPONENT under them; the set's loser on the ghost plate.
fn tags(b: &mut Batch, p: &Pen, a: &Atlas, d: &CardData, ghost: [bool; 2]) {
    let size = 29.3;
    let pad = 18.7;
    let nm = |n: &str| fit_name(n, 14, "\u{2026}").as_str().to_uppercase();
    let (me, opp) = (nm(d.strip.me.as_str()), nm(d.strip.opp.as_str()));
    let h = size * 1.25;
    for k in 0..2 {
        let word = if k == 0 { &me } else { &opp };
        let w = measure(a, TEXT_BROADCAST, size, word) + pad * 2.0;
        let x = if k == 0 { 4.0 } else { 636.0 - w };
        if ghost[k] {
            plate(b, p, a, x, TAG_Y, w, h, LINE);
            plate(b, p, a, x + 0.7, TAG_Y + 0.7, w - 1.4, h - 1.4, 0x1A1D22FF);
            text(b, p, a, x + w * 0.5, TAG_Y + size * 0.14, TEXT_BROADCAST, size, TEXT2, ALIGN_CENTER, 0.0, word);
        } else if k == 0 {
            b.shape(p, gu::SHAPE_GLOW, x, TAG_Y + 5.3, w, h, 2.0, 0.0, 14.0, with_alpha(ME, 0x5A), 0);
            word_plate(b, p, a, x, TAG_Y, size, pad, ME, 0xFFFFFFFF, word);
        } else {
            word_plate(b, p, a, x, TAG_Y, size, pad, THEM, look::BG, word);
        }
    }
    text(b, p, a, 0.0, TAG_Y + h + 4.0, TEXT_TAG, 7.3, MUTED, ALIGN_LEFT, 0.0, s(S::You));
    text(b, p, a, 640.0, TAG_Y + h + 4.0, TEXT_TAG, 7.3, MUTED, ALIGN_RIGHT, 0.0, s(S::Opponent));
}

/// One row of the game list: (game number, stage, the next game, a game not played).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameRow {
    /// Played or chosen: its stage.
    Stage(u16),
    /// The next game, its stage still to pick (the loser's counterpick).
    Counterpick,
    /// The game on now, its stage not known yet.
    Now,
    /// Not played yet.
    IfNeeded,
}

/// The game list (pure, tested by the demos): the over card lists the games played; the intro card every game of the
/// set (best-of, 3 where not known), the next one's counterpick and "if needed" for the rest.
pub fn game_rows(card: &Card, best_of: u8) -> ([GameRow; 5], usize) {
    let mut rows = [GameRow::IfNeeded; 5];
    match *card {
        Card::Over { games, .. } => {
            let mut n = 0;
            for g in games.iter().flatten() {
                rows[n] = GameRow::Stage(*g);
                n += 1;
            }
            (rows, n)
        }
        Card::Intro { game_no, games, .. } => {
            let n = (if best_of == 0 { 3 } else { best_of }).max(game_no).min(5) as usize;
            for (i, r) in rows[..n].iter_mut().enumerate() {
                let g = i as u8 + 1;
                *r = match games[i] {
                    Some(st) => GameRow::Stage(st),
                    None if g == game_no && g >= 2 => GameRow::Counterpick,
                    None if g <= game_no => GameRow::Now,
                    None => GameRow::IfNeeded,
                };
            }
            (rows, n)
        }
        Card::None => (rows, 0),
    }
}

/// The game list (`.games`): the shade over the bottom, each game's tag, pip, stage icon and name; the right side's
/// NEXT · LOSER PICKS or A CONTINUE.
fn games(b: &mut Batch, p: &Pen, a: &mut Atlas, cache: &mut super::ArtCache, d: &CardData) {
    let y = GAMES_Y;
    let h = 480.0 - y;
    b.rect(p, a, -720.0, y, 2080.0, 60.0, 0x06080AD1, 0.0);
    b.rect(p, a, -720.0, y, 2080.0, 0.7, RULE, 0.0);
    let cy = y + h * 0.5;
    let best_of = d.strip.best_of;
    let (rows, n) = game_rows(&d.card, best_of);
    let mut x = 0.0;
    for (i, r) in rows[..n].iter().enumerate() {
        let tag = fill(S::GameShort, &(i + 1).to_string());
        text(b, p, a, x, cy - 5.0, TEXT_TAG, 8.7, MUTED, ALIGN_LEFT, 0.0, tag.as_str());
        x += measure(a, TEXT_TAG, 8.7, tag.as_str()) + 6.7;
        let (pip, name, c): (u32, String, u32) = match *r {
            GameRow::Stage(_) => (STEEL, String::new(), TEXT2),
            GameRow::Counterpick => (STEEL, s(S::Counterpick).to_uppercase(), TEXT),
            GameRow::Now => (with_alpha(STEEL, 0xFF), String::new(), TEXT),
            GameRow::IfNeeded => (with_alpha(STEEL, 0x66), s(S::IfNeeded).to_uppercase(), TEXT2),
        };
        plate(b, p, a, x, cy - 6.0, 5.3, 12.0, pip);
        x += 5.3 + 6.7;
        let name = if let GameRow::Stage(id) = *r {
            let (iw, ih) = (29.3, 21.3);
            match cache.stage(a, id, 0) {
                Some(rr) => art(b, p, rr, x, cy - ih * 0.5, iw, ih, true, 0xFFFFFFFF),
                None => flat_frame(b, p, a, x, cy - ih * 0.5, iw, ih, "", false),
            }
            x += iw + 6.7;
            stage_name(id).to_uppercase()
        } else {
            name
        };
        if !name.is_empty() {
            text(b, p, a, x, cy - 7.5, TEXT_BROADCAST, 12.0, c, ALIGN_LEFT, 0.0, &name);
            x += measure(a, TEXT_BROADCAST, 12.0, &name);
        }
        x += 20.0;
    }
    match d.card {
        Card::Over { .. } => {
            if let Some((key, word)) = over_keys(&d.card) {
                let w = s(word);
                let tw = measure(a, TEXT_TAG, 7.3, w);
                text(b, p, a, 640.0, cy - 4.5, TEXT_TAG, 7.3, TEXT2, ALIGN_RIGHT, 0.0, w);
                key_cap(b, p, a, 640.0 - tw - 6.0 - 15.0, cy - 7.5, 15.0, key);
            }
        }
        Card::Intro { kind: CardKind::Score, game_no, .. } if d.board && game_no >= 2 => {
            text(b, p, a, 640.0, cy - 4.5, TEXT_TAG, 7.3, TEXT2, ALIGN_RIGHT, 0.0, s(S::NextLoserPicks));
        }
        _ => {}
    }
}

/// The mid column (`.mid`): the meta plate (event · BO{n}) and the card's head (GAME n / SET OVER).
fn mid(b: &mut Batch, p: &Pen, a: &Atlas, d: &CardData, head: &str) {
    let mut meta = String::new();
    if !d.strip.head_event.is_empty() {
        meta.push_str(d.strip.head_event.as_str());
    }
    if d.strip.best_of > 0 {
        if !meta.is_empty() {
            meta.push_str(" \u{B7} ");
        }
        meta.push_str(fill(S::BestOf, &d.strip.best_of.to_string()).as_str());
    }
    if !meta.is_empty() {
        centred_plate(b, p, a, 26.7, 12.0, 12.0, STEEL, TEXT, &meta.to_uppercase());
    }
    centred_plate(b, p, a, 54.0, 22.7, 17.3, THEM, look::BG, &head.to_uppercase());
}

/// The tiny plate's words (pure, tested): `GAME n · m-t` (my wins first); the score is the counted one the card has.
/// A plain hyphen: the UI font has no en dash (it drew "?" in the Dec 9 shot). Player-facing wording: the owner
/// approves it.
pub fn tiny_words(game_no: u8, score: [u8; 2]) -> String {
    format!("{} \u{B7} {}-{}", fill(S::Game, &game_no.to_string()).as_str().to_uppercase(), score[0], score[1])
}

/// The tiny plate's size (band units): one glance during the short load (Dec 9 owner verdict: the full card showed a
/// frame or two and was too dense to read).
const TINY_SIZE: f32 = 22.0;
const TINY_PAD: f32 = 16.0;
/// Its top: the band's middle, the plate's height half above it.
const TINY_Y: f32 = 240.0 - TINY_SIZE * 1.25 * 0.5;

/// The intro card as the live set flow shows it (Dec 9): a plain dark cover (it still hides the select between the
/// lock-in and the match) with one small plate, the game number and the set score; under it the status word when the
/// card is a wait (counting, waiting, review), nothing else.
fn tiny(b: &mut Batch, p: &Pen, a: &Atlas, d: &CardData, kind: CardKind, game_no: u8, score: [u8; 2]) {
    b.rect(p, a, -720.0, -40.0, 2080.0, 560.0, look::BG, 0.0);
    let word = tiny_words(game_no, score);
    centred_plate(b, p, a, TINY_Y, TINY_SIZE, TINY_PAD, STEEL, TEXT, &word);
    if let Some(line) = status_line(kind, game_no, &d.strip.opp.as_str().to_uppercase()) {
        let w = line.as_str().to_uppercase();
        text(b, p, a, 320.0, TINY_Y + TINY_SIZE * 1.25 + 10.0, TEXT_TAG, 8.7, TEXT2, ALIGN_CENTER, 0.0, &w);
    }
}

/// The card, into `b` (band space, layer MENU): opaque, to the window's edges.
pub fn draw(b: &mut Batch, p: &mut Pen, a: &mut Atlas, cache: &mut super::ArtCache, d: &CardData) {
    if let (true, Card::Intro { kind, game_no, score, .. }) = (d.tiny, d.card) {
        tiny(b, p, a, d, kind, game_no, score);
        return;
    }
    let (me, opp) = (d.strip.me.as_str().to_string(), d.strip.opp.as_str().to_string());
    ground(b, p, a);
    sides(b, p, a);
    cut(b, p, a);
    match d.card {
        Card::None => {}
        Card::Intro { kind, game_no, score, .. } => {
            portrait(b, p, a, cache, 0, d.chars[0], &me, false);
            portrait(b, p, a, cache, 1, d.chars[1], &opp, false);
            mid(b, p, a, d, fill(S::Game, &game_no.to_string()).as_str());
            let e = if d.tick == u16::MAX { 1.0 } else { motion::ease(Motion::ScoreTick, d.tick) };
            let [m, t] = score;
            digit(b, p, a, 0, m, if m > t { Digit::Lead } else { Digit::Solid }, e);
            digit(b, p, a, 1, t, if t > m { Digit::Lead } else { Digit::Solid }, e);
            if let Some(line) = status_line(kind, game_no, &opp.to_uppercase()) {
                let word = line.as_str().to_uppercase();
                let (bg, fg, wait) = match kind {
                    CardKind::Review => (LIVE, 0xFFFFFFFF, false),
                    CardKind::Waiting => (0x191D23FF, TEXT, true),
                    _ => (STEEL, TEXT, true),
                };
                let w = centred_plate(b, p, a, LINE_Y, 21.3, 17.3, bg, fg, &word);
                if wait {
                    dots(b, p, a, 320.0 + w * 0.5 + 6.0, LINE_Y + 21.0, TEXT2, d.frame);
                }
            }
            tags(b, p, a, d, [false, false]);
        }
        Card::Over { won, score, .. } => {
            let line = over_line(won, d.word);
            // the loser's side dims only on the site's count with its winner
            let lost = match line {
                OverLine::Wins(true) => [false, true],
                OverLine::Wins(false) => [true, false],
                _ => [false, false],
            };
            portrait(b, p, a, cache, 0, d.chars[0], &me, lost[0]);
            portrait(b, p, a, cache, 1, d.chars[1], &opp, lost[1]);
            mid(b, p, a, d, s(S::SetOver));
            let [m, t] = score;
            match line {
                OverLine::Wins(w) => {
                    digit(b, p, a, 0, m, if w { Digit::Lead } else { Digit::Hollow }, 1.0);
                    digit(b, p, a, 1, t, if w { Digit::Hollow } else { Digit::Lead }, 1.0);
                    let name = if w { &me } else { &opp };
                    let word = fill(S::Wins, &fit_name(name, 14, "\u{2026}").as_str().to_uppercase()).as_str().to_uppercase();
                    let (bg, fg) = if w { (ME, 0xFFFFFFFF) } else { (THEM, look::BG) };
                    if w {
                        let ww = measure(a, TEXT_BROADCAST, 21.3, &word) + 34.6;
                        b.shape(p, gu::SHAPE_GLOW, 320.0 - ww * 0.5, LINE_Y + 5.0, ww, 26.0, 2.0, 0.0, 14.0, with_alpha(ME, 0x5A), 0);
                    }
                    centred_plate(b, p, a, LINE_Y, 21.3, 17.3, bg, fg, &word);
                }
                OverLine::Counted => {
                    // the site's score with no winner named
                    digit(b, p, a, 0, m, Digit::Solid, 1.0);
                    digit(b, p, a, 1, t, Digit::Solid, 1.0);
                }
                OverLine::Final(k) => {
                    // a final word that is no count: the word alone (no score, no spinner)
                    let bg = if k == S::SetUnderReview { LIVE } else { STEEL };
                    centred_plate(b, p, a, LINE_Y, 21.3, 17.3, bg, if bg == LIVE { 0xFFFFFFFF } else { TEXT }, &s(k).to_uppercase());
                }
                OverLine::Wait => {
                    // not answered: no digits, no winner (never a projected result)
                    spinner(b, p, a, 320.0, 205.0, d.frame);
                    centred_plate(b, p, a, LINE_Y, 21.3, 17.3, STEEL, TEXT, &s(S::WaitingForResult).to_uppercase());
                }
            }
            if let Some(k) = note_line(d.note) {
                let y = if line == OverLine::Counted { LINE_Y } else { LINE_Y + 34.0 };
                centred_plate(b, p, a, y, 12.0, 10.0, 0x191D23FF, TEXT2, &s(k).to_uppercase());
            }
            tags(b, p, a, d, lost);
        }
    }
    games(b, p, a, cache, d);
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_modes::tu::setflow_strings::{fill, s, S};
    use melee_modes::tu::setflow_view::{Card, CardKind};
    use melee_modes::tu::slippi_css::{ranked_inputs, Ladder, OverNote, OverWord, CONN_IDLE, LADDER, LP_OVER, LREQ_DONE};

    /// agy #3: the portraits are keyed by port CharacterKind; an external id (Falco 20) goes through ExtToPortCKind.
    #[test]
    fn portrait_uses_port_kind() {
        let ck = melee_engine::mex_host::ExtToPortCKind(20);
        assert_eq!(portrait_ck(20), ck);
        melee_modhost::ui::fighter_art::set(vec![melee_modhost::ui::fighter_art::Art {
            ck,
            icon: None,
            portrait: Some(melee_modhost::ui::fighter_art::Pic { w: 2, h: 2, rgba: vec![255; 16] }),
        }]);
        let mut a = melee_gx::ui::Atlas::new();
        let mut cache = super::super::ArtCache::default();
        assert!(cache.fighter(&mut a, 20).is_some(), "Falco's portrait by the port kind");
        assert!(cache.fighter(&mut a, 9).is_none(), "no art: the flat frame");
        melee_modhost::ui::fighter_art::set(Vec::new());
    }

    /// Dec 9 owner verdict: the intro card is a tiny plate, the game number and the set score only. The live layer
    /// draws it (a handful of quads, no portraits, no game list), still covering the whole window.
    #[test]
    fn intro_is_a_tiny_plate() {
        assert_eq!(tiny_words(1, [0, 0]), "GAME 1 \u{B7} 0-0");
        assert_eq!(tiny_words(3, [1, 1]), "GAME 3 \u{B7} 1-1");
        let strip = melee_modes::tu::setflow_view::Strip::default();
        let mk = |tiny| CardData {
            card: Card::Intro { kind: CardKind::Launch, game_no: 2, score: [1, 0], games: [Some(0x1F), None, None, None, None] },
            strip,
            chars: [Some(20), Some(20)],
            board: false,
            tick: u16::MAX,
            frame: 0,
            word: OverWord::Pending,
            note: OverNote::None,
            tiny,
        };
        let draw_n = |d: CardData| {
            let mut b = Batch::with_capacity(4096);
            let mut a = melee_gx::ui::Atlas::new();
            let mut cache = super::super::ArtCache::default();
            let mut p = Pen::new(0xFFFE);
            b.begin();
            draw(&mut b, &mut p, &mut a, &mut cache, &d);
            b.finish(false);
            (b.frame.quads.len(), b.frame.quads.iter().any(|q| q.rect[2] >= 2000.0))
        };
        let (tiny_q, tiny_cover) = draw_n(mk(true));
        let (big_q, _) = draw_n(mk(false));
        assert!(tiny_cover, "the plate's ground still covers the window");
        assert!(tiny_q * 4 < big_q, "the plate is far lighter than the card ({tiny_q} vs {big_q} quads)");
    }

    #[test]
    fn card_kinds_draw_their_line() {
        assert_eq!(status_line(CardKind::Counting, 1, "MORROW").unwrap().as_str(), fill(S::CountingGame, "1").as_str());
        assert_eq!(status_line(CardKind::Waiting, 1, "MORROW").unwrap().as_str(), fill(S::WaitingFor, "MORROW").as_str());
        assert_eq!(status_line(CardKind::Review, 2, "MORROW").unwrap().as_str(), s(S::SetUnderReview));
        assert_eq!(status_line(CardKind::Score, 2, "MORROW"), None, "the score alone");
        assert_eq!(status_line(CardKind::Launch, 2, "MORROW"), None);
    }

    /// A on the over card does what today's set-over panel does (`ranked_inputs` on `LP_OVER` writes `LREQ_DONE`):
    /// the card names that key and adds no route of its own.
    #[test]
    fn continue_goes_where_the_flow_goes() {
        let over = Card::Over { won: Some(true), score: [2, 1], games: [None; 5] };
        assert_eq!(over_keys(&over), Some(("A", S::Continue)));
        assert_eq!(over_keys(&Card::Over { won: None, score: [2, 1], games: [None; 5] }), Some(("A", S::Continue)));
        assert_eq!(over_keys(&Card::Intro { kind: CardKind::Score, game_no: 2, score: [1, 0], games: [None; 5] }), None);
        LADDER.with(|l| *l = Ladder { on: true, phase: LP_OVER, ..Default::default() });
        ranked_inputs(melee_types::HSD_PAD_A as u32, CONN_IDLE, true);
        assert_eq!(LADDER.with(|l| l.req), LREQ_DONE);
        LADDER.with(|l| *l = Ladder::default());
        let src = include_str!("cards.rs");
        for bad in [concat!(".req", " ="), concat!("LREQ", "_DONE;"), concat!("trigger", " &")] {
            assert!(!src.contains(bad), "the card writes no request: {bad}");
        }
    }

    /// Fix round 1: each site word gives its line; only Pending waits (a final word never shows the spinner); the
    /// set's problem has its own line.
    #[test]
    fn over_words_draw_their_line() {
        assert_eq!(over_line(None, OverWord::Pending), OverLine::Wait);
        assert_eq!(over_line(Some(true), OverWord::Counted), OverLine::Wins(true));
        assert_eq!(over_line(Some(false), OverWord::Counted), OverLine::Wins(false));
        assert_eq!(over_line(None, OverWord::Counted), OverLine::Counted, "counted, no winner: the score, no spinner");
        assert_eq!(over_line(None, OverWord::Review), OverLine::Final(S::SetUnderReview));
        assert_eq!(over_line(None, OverWord::NotCounted), OverLine::Final(S::NotCounted));
        for w in [OverWord::Counted, OverWord::Review, OverWord::NotCounted] {
            for won in [None, Some(true), Some(false)] {
                assert_ne!(over_line(won, w), OverLine::Wait, "{w:?} is final");
            }
        }
        assert_eq!(s(S::NotCounted), "Not counted");
        assert_eq!(note_line(OverNote::None), None);
        assert_eq!(note_line(OverNote::Forfeited).map(s), Some("Set forfeited"));
        assert_eq!(note_line(OverNote::SavedLater).map(s), Some("Result saved, sending later"));
        assert_eq!(note_line(OverNote::Refused).map(s), Some("Result refused"));
    }

    #[test]
    fn game_rows_split() {
        let intro = |game_no, games| Card::Intro { kind: CardKind::Score, game_no, score: [1, 0], games };
        // game 2 of a BO3 after game 1 on Battlefield: the counterpick, then if needed
        let (r, n) = game_rows(&intro(2, [Some(0x1F), None, None, None, None]), 3);
        assert_eq!((n, &r[..n]), (3, &[GameRow::Stage(0x1F), GameRow::Counterpick, GameRow::IfNeeded][..]));
        // game 1 before its stage is struck to: on now, then if needed
        let (r, n) = game_rows(&intro(1, [None; 5]), 3);
        assert_eq!(&r[..n], &[GameRow::Now, GameRow::IfNeeded, GameRow::IfNeeded]);
        // the stage once chosen
        let (r, _) = game_rows(&intro(2, [Some(0x1F), Some(0x08), None, None, None]), 3);
        assert_eq!(r[1], GameRow::Stage(0x08));
        // best-of not known (a ladder set): 3
        assert_eq!(game_rows(&intro(1, [None; 5]), 0).1, 3);
        assert_eq!(game_rows(&intro(2, [None; 5]), 5).1, 5);
        // the over card: the games played only
        let over = Card::Over { won: None, score: [2, 1], games: [Some(0x1C), Some(0x1F), Some(0x08), None, None] };
        let (r, n) = game_rows(&over, 3);
        assert_eq!(&r[..n], &[GameRow::Stage(0x1C), GameRow::Stage(0x1F), GameRow::Stage(0x08)]);
    }
}
