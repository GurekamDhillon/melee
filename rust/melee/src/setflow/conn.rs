//! The connection panel (set-flow screens plan, Task 13): while a set waits for a dropped player (the procedure's
//! `PH_REJOIN`, the ladder's `LP_REJOIN`), a panel over a scrim on the select, with the score strip over it. Laid out on
//! the 4:3 band from mockup 08 (menu/pipeline/setflow/setflow.py `conn_screen`, authored at 1280x720 with the band at
//! x 160..1120: band = (css - 160) * 2/3 in x, css * 2/3 in y).
//!
//! It reads "DISCONNECTED" for the opponent and "RECONNECTING" when I dropped. The bar and the clock are the site's
//! rejoin seconds when it gives them, else the game's own re-dial (`Ladder.secs`). The hold-Z ring is today's hold:
//! `mid_set_keys` runs for every set and fills `Online.z_hold`; the ring shows it over `FORFEIT_HOLD`, and
//! "Forfeit set?" (`Ladder.confirm`) replaces the ring row once the hold completes. Nothing here reads input or writes
//! a request. Menus only: the layer has no panel outside the select.

use super::board::{self, measure, plate, text, with_alpha, word_plate};
use super::look::{self, LINE, LIVE, ME, MUTED, RULE, SHEAR, STEEL, TEXT, TEXT2, THEM};
use melee_gx::ui::{self as gu, Atlas};
use melee_modes::tu::setflow_strings::{s, S};
use melee_modes::tu::setflow_view::{fit_name, ConnView, ErrView, Strip};
use melee_modes::tu::slippi_css::{Ladder, FORFEIT_HOLD, LP_REJOIN};
use melee_modhost::ui::cmd::{Batch, Pen, ALIGN_LEFT, ALIGN_RIGHT, TEXT_BROADCAST, TEXT_TAG};

/// Everything the panel draws this frame (the layer builds it each tick on the select).
#[derive(Clone, Copy, Debug)]
pub struct ConnData {
    pub view: ConnView,
    pub strip: Strip,
    /// "Forfeit set?" is up (`Ladder.confirm`).
    pub confirm: bool,
    /// The seconds left ([`clock`]); None: no timer known.
    pub secs: Option<i16>,
    /// The wait's whole length (the layer's `conn_total`).
    pub total: i16,
    /// Ticks the panel has shown (the dots).
    pub frame: u32,
}

/// A set flow's connection error this frame (Task 14, audit #13): the panel's look, the session's words.
#[derive(Clone, Copy, Debug)]
pub struct ErrData {
    pub view: ErrView,
    pub strip: Strip,
    /// "Forfeit set?" is up (`Ladder.confirm`).
    pub confirm: bool,
}

/// The ring row: the hold's ring with its fill, or the question once the hold completed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HoldRow {
    Ring(f32),
    Question,
}

/// The ring's fill for `hold` frames of Z: today's `FORFEIT_HOLD`, never past full.
pub fn ring_fill(hold: u16) -> f32 {
    (hold as f32 / FORFEIT_HOLD as f32).min(1.0)
}

/// The ring row (pure, tested): the question when `confirm` (`Ladder.confirm`), else the ring at `v.hold`.
pub fn hold_row(v: &ConnView, confirm: bool) -> HoldRow {
    if confirm {
        HoldRow::Question
    } else {
        HoldRow::Ring(ring_fill(v.hold))
    }
}

/// The panel's word: DISCONNECTED for the opponent, RECONNECTING when I dropped.
pub fn title(v: &ConnView) -> S {
    if v.me_dropped {
        S::Reconnecting
    } else {
        S::Disconnected
    }
}

/// The status row's word before the dots: the site's word awaited (`v.site_wait`), else RECONNECTING when the title
/// does not already say it (the opponent dropped); None: the dots alone.
pub fn status_word(v: &ConnView) -> Option<S> {
    if v.site_wait {
        Some(S::WaitingForSite)
    } else if !v.me_dropped {
        Some(S::Reconnecting)
    } else {
        None
    }
}

/// The seconds left: the site's (`rejoin_secs`, in `v.secs`) when it gives them, else the game's own re-dial
/// (`Ladder.secs` while `LP_REJOIN`); None: neither.
pub fn clock(v: &ConnView, lad: &Ladder) -> Option<i16> {
    if v.secs >= 0 {
        Some(v.secs)
    } else if lad.phase == LP_REJOIN && lad.secs >= 0 {
        Some(lad.secs.min(i16::MAX as i32) as i16)
    } else {
        None
    }
}

/// The bar's cells.
pub const CELLS: i32 = 30;

/// The bar's lit cells: the time left of the wait (rounded up), all of them when the length is not known.
pub fn cells_on(secs: i16, total: i16) -> i32 {
    if total <= 0 {
        return CELLS;
    }
    ((secs.max(0) as i32 * CELLS + total as i32 - 1) / total as i32).min(CELLS)
}

fn mmss(secs: i16) -> String {
    let s = secs.max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

// ---- the layout (band units) ------------------------------------------------------------------------------------

/// The panel (`.cp`: left 320, top 196, 640 x 330).
const P: [f32; 4] = [106.7, 130.7, 426.7, 220.0];
/// The inner side margins (`left: 32px`, `right: 32px`; the head's right 28px).
const IN: f32 = 21.3;
/// The rows' tops from the panel's: the head (22), the title (62), the status (146), the bar (180), the hold row's
/// rule (330 - 26 - 86) and its ring (+22).
const HD_Y: f32 = 14.7;
const TTL_Y: f32 = 41.3;
const ST_Y: f32 = 97.3;
const BAR_Y: f32 = 120.0;
const RULE_Y: f32 = 145.3;
const RING_Y: f32 = 160.0;
/// The status line's size (`.st`: 18px at 1280x720, the panel's readable line) and the error's, never smaller.
pub const STATUS_SIZE: f32 = 12.0;
pub const ERR_SIZE: f32 = 13.3;
/// The error's line pitch.
const ERR_PITCH: f32 = 18.7;
/// The ring (`svg` 64, r 26, stroke 5).
const RING_D: f32 = 42.7;
const RING_R: f32 = 17.3;
const RING_W: f32 = 3.3;

/// The panel's small mono labels (`.lab`: 11px, muted, upper case).
fn lab(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, align: i32, k: S) {
    text(b, p, a, x, y, TEXT_TAG, 7.3, MUTED, align, 0.0, &s(k).to_uppercase());
}

/// Three fading dots after the status word (the re-dial runs).
fn dots(b: &mut Batch, p: &Pen, a: &Atlas, x: f32, y: f32, frame: u32) {
    let lead = (frame / 12) % 3;
    for k in 0..3u32 {
        let al = match (k + 3 - lead) % 3 {
            0 => 0xFF,
            1 => 0xA6,
            _ => 0x59,
        };
        b.rect(p, a, x + k as f32 * 5.3, y, 4.0, 4.0, with_alpha(TEXT, al), SHEAR);
    }
}

/// The hold ring: the steel track, the coral arc clockwise from the top over `fill`, the Z in it.
fn ring(b: &mut Batch, p: &Pen, a: &Atlas, cx: f32, cy: f32, fill: f32) {
    let d = RING_R * 2.0 + RING_W;
    b.shape(p, gu::SHAPE_BOX, cx - d * 0.5, cy - d * 0.5, d, d, d * 0.5, RING_W, 0.0, 0, STEEL);
    let n = 64;
    let lit = (fill * n as f32).round() as usize;
    let seg = std::f32::consts::TAU * RING_R / n as f32 + 0.6;
    for i in 0..lit.min(n) {
        let ang = -std::f32::consts::FRAC_PI_2 + (i as f32 + 0.5) / n as f32 * std::f32::consts::TAU;
        let (px, py) = (cx + ang.cos() * RING_R, cy + ang.sin() * RING_R);
        let mut q = *p;
        q.rot = ang + std::f32::consts::FRAC_PI_2;
        q.piv = [px, py];
        b.rect(&q, a, px - seg * 0.5, py - RING_W * 0.5, seg, RING_W, ME, 0.0);
    }
    text(b, p, a, cx, cy - 9.5, TEXT_BROADCAST, 16.0, TEXT, melee_modhost::ui::cmd::ALIGN_CENTER, 0.0, "Z");
}

/// The panel, into `b` (band space, layer MENU), over whatever the layer drew under it: the scrim, the score strip,
/// the panel.
pub fn draw(b: &mut Batch, p: &mut Pen, a: &mut Atlas, d: &ConnData) {
    let a = &*a;
    let v = &d.view;
    // the scrim (`rgba(6,8,10,.72)`) to the window's edges
    b.rect(p, a, -720.0, -40.0, 2080.0, 560.0, 0x06080AB8, 0.0);
    board::strip(b, p, a, &d.strip);
    let [x, y, w, _] = P;
    let side = if v.me_dropped { ME } else { THEM };
    panel(b, p, a, side);
    lab(b, p, a, x + w - 18.7, y + HD_Y, ALIGN_RIGHT, S::SetPaused);
    let (lx, rx) = (x + IN, x + w - IN);
    // the title: who dropped on their plate, then the word
    let who = if v.me_dropped { d.strip.me.as_str() } else { d.strip.opp.as_str() };
    let name = fit_name(who, 14, "\u{2026}").as_str().to_uppercase();
    let (bg, fg) = if v.me_dropped { (ME, 0xFFFF_FFFF) } else { (THEM, look::BG) };
    let pw = word_plate(b, p, a, lx + SHEAR * 16.7, y + TTL_Y, 26.7, 13.3, bg, fg, &name);
    text(b, p, a, lx + SHEAR * 16.7 + pw + 12.0, y + TTL_Y + 0.7, TEXT_BROADCAST, 30.7, TEXT, ALIGN_LEFT, 0.0, &s(title(v)).to_uppercase());
    // the status: RECONNECTING and the dots (the dots alone when the title already says it), the clock; a set that
    // waits for the site's word (rust-port 407d01698) says that instead
    let mut dx = lx;
    if let Some(k) = status_word(v) {
        let word = s(k).to_uppercase();
        text(b, p, a, lx, y + ST_Y, TEXT_TAG, STATUS_SIZE, TEXT, ALIGN_LEFT, 0.0, &word);
        dx += measure(a, TEXT_TAG, STATUS_SIZE, &word) + 8.0;
    }
    dots(b, p, a, dx, y + ST_Y + 6.0, d.frame);
    if let Some(secs) = d.secs {
        let t = if d.total > 0 { format!("{} / {}", mmss(secs), mmss(d.total)) } else { mmss(secs) };
        text(b, p, a, rx, y + ST_Y, TEXT_TAG, STATUS_SIZE, TEXT, ALIGN_RIGHT, 0.0, &t);
    }
    // the bar: 30 sheared cells, the time left lit in the dropped side's colour
    let on = d.secs.map_or(0, |s| cells_on(s, d.total));
    let gap = 2.7;
    let cw = (rx - lx - gap * (CELLS - 1) as f32) / CELLS as f32;
    for k in 0..CELLS {
        let c = if k < on { side } else { STEEL };
        plate(b, p, a, lx + 1.0 + k as f32 * (cw + gap), y + BAR_Y, cw, 8.0, c);
    }
    hold(b, p, a, hold_row(v, d.confirm), v.forfeit_line);
}

/// The panel's frame: its drop shadow, the raised face with its hairline, the darker left fading in (#15191e ->
/// raised at 80%), the `side` edge; the head's live dot and CONNECTION.
fn panel(b: &mut Batch, p: &Pen, a: &Atlas, side: u32) {
    let [x, y, w, h] = P;
    b.shape(p, gu::SHAPE_GLOW, x, y + 18.7, w, h, 4.0, 0.0, 26.0, 0x00000099, 0);
    b.shape(p, gu::SHAPE_BOX, x, y, w, h, 4.0, 0.7, 0.0, look::RAISED, LINE);
    let n = 16;
    let sw = (w * 0.8 - 4.0) / n as f32;
    for k in 0..n {
        let al = 0xFF * (n - k) as u32 / n as u32;
        b.rect(p, a, x + 3.3 + sw * k as f32, y + 0.7, sw + 0.1, h - 1.4, with_alpha(0x15191EFF, al), 0.0);
    }
    b.rect(p, a, x, y, 3.3, h, side, 0.0);
    let lx = x + IN;
    b.shape(p, gu::SHAPE_GLOW, lx - 2.0, y + HD_Y - 1.3, 10.7, 10.7, 5.3, 0.0, 4.0, with_alpha(LIVE, 0x90), 0);
    b.shape(p, gu::SHAPE_BOX, lx, y + HD_Y + 0.7, 6.7, 6.7, 3.3, 0.0, 0.0, LIVE, 0);
    lab(b, p, a, lx + 13.3, y + HD_Y, ALIGN_LEFT, S::Connection);
}

/// The hold row: its rule, then the ring with HOLD Z TO LEAVE (the set flows' one Z prompt), or the question once the
/// hold completed.
fn hold(b: &mut Batch, p: &Pen, a: &Atlas, row: HoldRow, forfeit_line: bool) {
    let [x, y, w, _] = P;
    let (lx, rx) = (x + IN, x + w - IN);
    b.rect(p, a, lx, y + RULE_Y, rx - lx, 0.7, RULE, 0.0);
    let cy = y + RING_Y + RING_D * 0.5;
    match row {
        HoldRow::Ring(fill) => {
            ring(b, p, a, lx + RING_D * 0.5, cy, fill);
            text(b, p, a, lx + RING_D + 12.0, cy - 10.0, TEXT_BROADCAST, 17.3, TEXT, ALIGN_LEFT, 0.0, &s(S::HoldZToLeave).to_uppercase());
            if forfeit_line {
                lab(b, p, a, rx, cy - 5.0, ALIGN_RIGHT, S::LeavingForfeits);
            }
        }
        HoldRow::Question => {
            text(b, p, a, lx, cy - 10.0, TEXT_BROADCAST, 17.3, ME, ALIGN_LEFT, 0.0, &s(S::ForfeitSet).to_uppercase());
            text(b, p, a, rx, cy - 6.0, TEXT_TAG, 9.0, TEXT2, ALIGN_RIGHT, 0.0, &s(S::AForfeitBBack).to_uppercase());
        }
    }
}

/// A set flow's connection error (Task 14, audit #13), into `b` over whatever the layer drew under it: the scrim, the
/// score strip, the panel's frame with a red edge, the session's words (wrapped, at least the status line's size), and
/// the hold row (hold Z still leaves the set; Z clears the error, `mid_set_keys`).
pub fn draw_error(b: &mut Batch, p: &mut Pen, a: &mut Atlas, d: &ErrData) {
    let a = &*a;
    b.rect(p, a, -720.0, -40.0, 2080.0, 560.0, 0x06080AB8, 0.0);
    board::strip(b, p, a, &d.strip);
    panel(b, p, a, LIVE);
    let [x, y, w, _] = P;
    let lx = x + IN;
    for k in 0..(d.view.n as usize).min(4) {
        text(b, p, a, lx, y + TTL_Y + k as f32 * ERR_PITCH, TEXT_TAG, ERR_SIZE, TEXT, ALIGN_LEFT, w - 2.0 * IN, d.view.lines[k].as_str());
    }
    let ring = if d.confirm { HoldRow::Question } else { HoldRow::Ring(ring_fill(d.view.hold)) };
    hold(b, p, a, ring, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setflow::SetFlowLayer;
    use melee_modes::tu::setflow::Flow;
    use melee_modes::tu::setflow_opt::{project, Optimism};
    use melee_modes::tu::setflow_view::conn;
    use melee_modes::tu::slippi_css::{Ladder, Online, FORFEIT_HOLD, LP_REJOIN};
    use melee_modes::tu::slippi_proc::{Proc, PF_GUIDED, PH_REJOIN};
    use melee_modhost::ui::cmd::Batch;
    use melee_gx::ui::Atlas;
    use melee_types::{GS_CSS, GS_VS};

    fn rejoin() -> Proc {
        Proc { front: PF_GUIDED, phase: PH_REJOIN, rejoin_secs: 12, ..Proc::default() }
    }

    fn lad(flow: Flow) -> Ladder {
        Ladder { on: true, mid_set: true, random_stage: flow == Flow::Ladder, phase: if flow == Flow::Ladder { LP_REJOIN } else { 0 }, secs: 20, ..Ladder::default() }
    }

    fn proc_for(flow: Flow) -> Proc {
        if flow == Flow::Guided { rejoin() } else { Proc::default() }
    }

    /// The ring fills with today's hold (`mid_set_keys` runs for every set: `o.z_hold` over `FORFEIT_HOLD`), the same
    /// in both set flows; the panel reads the cell and has no input path of its own.
    #[test]
    fn hold_ring_follows_today() {
        for flow in [Flow::Guided, Flow::Ladder] {
            for z in [0u16, 1, 30, 60, FORFEIT_HOLD - 1] {
                let on = Online { z_hold: z, ..Online::default() };
                let sh = project(&proc_for(flow), &Optimism::default());
                let v = conn(flow, &on, &lad(flow), &sh).unwrap_or_else(|| panic!("{flow:?}: a drop shows the panel"));
                assert_eq!(hold_row(&v, false), HoldRow::Ring(z as f32 / FORFEIT_HOLD as f32), "{flow:?} z {z}");
            }
        }
        // past the hold the ring is full (never over)
        assert_eq!(ring_fill(FORFEIT_HOLD + 9), 1.0);
    }

    /// "leaving forfeits the set" shows in both set flows: A on "Forfeit set?" forfeits on the site in both today. The
    /// question replaces the ring row once the hold completes (`Ladder.confirm`), in every set.
    #[test]
    fn forfeit_line_where_true() {
        for flow in [Flow::Guided, Flow::Ladder] {
            let on = Online { z_hold: 40, ..Online::default() };
            let sh = project(&proc_for(flow), &Optimism::default());
            let v = conn(flow, &on, &lad(flow), &sh).unwrap();
            assert!(v.forfeit_line, "{flow:?}");
            assert!(matches!(hold_row(&v, false), HoldRow::Ring(_)), "{flow:?}");
            assert_eq!(hold_row(&v, true), HoldRow::Question, "{flow:?}: the hold completed");
        }
    }

    /// The title: DISCONNECTED for the opponent, RECONNECTING when I dropped. The clock: the site's rejoin seconds,
    /// else the game's own re-dial (`lad.secs`).
    #[test]
    fn title_and_clock() {
        use melee_modes::tu::setflow_strings::S;
        let mut v = melee_modes::tu::setflow_view::ConnView { secs: 12, total: 30, forfeit_line: true, ..Default::default() };
        assert_eq!(title(&v), S::Disconnected);
        v.me_dropped = true;
        assert_eq!(title(&v), S::Reconnecting);
        let l = lad(Flow::Ladder);
        assert_eq!(clock(&v, &l), Some(12), "the site's");
        v.secs = -1;
        assert_eq!(clock(&v, &l), Some(20), "no site timer: the re-dial's");
        assert_eq!(clock(&v, &Ladder { phase: 0, ..l }), None, "neither");
        // the bar: the time left of the wait, out of 30 cells
        assert_eq!(cells_on(12, 30), 12);
        assert_eq!(cells_on(0, 30), 0);
        assert_eq!(cells_on(30, 30), 30);
        assert_eq!(cells_on(5, 0), 30, "no length known: full");
    }

    /// rust-port 407d01698: a set waiting for the site's word says so on the status row (never RECONNECTING), and with
    /// nothing dialled (`lad.secs` under 0) shows no clock, never 0:00.
    #[test]
    fn site_wait_status() {
        use melee_modes::tu::setflow_strings::S;
        let mut v = melee_modes::tu::setflow_view::ConnView { secs: -1, total: -1, forfeit_line: true, ..Default::default() };
        assert_eq!(status_word(&v), Some(S::Reconnecting));
        v.me_dropped = true;
        assert_eq!(status_word(&v), None, "the title already says it");
        v.site_wait = true;
        assert_eq!(status_word(&v), Some(S::WaitingForSite));
        v.me_dropped = false;
        assert_eq!(status_word(&v), Some(S::WaitingForSite));
        let l = Ladder { phase: LP_REJOIN, secs: -1, site_word: true, ..lad(Flow::Ladder) };
        let w = conn(Flow::Ladder, &Online::default(), &l, &project(&Proc::default(), &Optimism::default())).unwrap();
        assert!(w.site_wait);
        assert_eq!(clock(&w, &l), None, "nothing dialled: no clock");
    }

    /// Task 13's review (spec call 4): a guided drop with no site clock (`rejoin_secs` absent: -1) shows the game's own
    /// re-dial, not 0:00.
    #[test]
    fn guided_drop_without_site_clock_shows_the_redial() {
        let l = Ladder { phase: LP_REJOIN, secs: 20, ..lad(Flow::Guided) };
        let p = Proc { rejoin_secs: -1, ..rejoin() };
        let v = conn(Flow::Guided, &Online::default(), &l, &project(&p, &Optimism::default())).unwrap();
        assert_eq!(clock(&v, &l), Some(20), "the re-dial's");
        let v = conn(Flow::Guided, &Online::default(), &l, &project(&rejoin(), &Optimism::default())).unwrap();
        assert_eq!(clock(&v, &l), Some(12), "the site's when it gives one");
    }

    /// Task 14 (audit #13): in a set flow the error is the layer's, in the connection panel's look, at a size no smaller
    /// than the panel's status line (the readable line at 1080p); its words are the session's, and a drop's are the
    /// table's, the same as Unranked's. Outside a set the error stays Slippi's text panel (the layer is off).
    #[test]
    fn set_error_readable() {
        use melee_modes::tu::setflow_strings::{s, S};
        use melee_modes::tu::slippi_css::CONN_ERROR;
        assert!(ERR_SIZE >= STATUS_SIZE, "{ERR_SIZE} < {STATUS_SIZE}");
        assert_eq!(crate::slippi_css_host::opp_left_words(), s(S::OpponentDisconnected));
        assert!(crate::slippi_css_host::opp_left_words().contains("disconnected"), "the Unranked check (`e.contains`) still matches");
        let on = Online { mode: melee_modes::tu::slippi_online::MODE_DIRECT, conn: CONN_ERROR, error: crate::slippi_css_host::opp_left_words().into(), ..Online::default() };
        let l = Ladder { on: true, mid_set: true, random_stage: true, ..Ladder::default() };
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &on, &l, &Proc::default());
        let e = sf.error().expect("the set's error panel");
        assert_eq!(e.lines[0].as_str(), s(S::OpponentDisconnected));
        assert_eq!(e.n, 1);
        assert!(quads(&mut sf) > 0);
        // a long session error wraps, at most four lines
        let long = Online { error: "matchmaking: server error: the service could not reach the other player in time, try again later please".into(), ..on.clone() };
        sf.step(GS_CSS as u8, true, &long, &l, &Proc::default());
        let e = sf.error().unwrap();
        assert!(e.n >= 2 && e.n <= 4 && !e.lines[0].as_str().starts_with("matchmaking"), "{e:?}");
        // linked again: no error panel
        sf.step(GS_CSS as u8, true, &Online { conn: melee_modes::tu::slippi_css::CONN_SUCCESS, ..on.clone() }, &l, &Proc::default());
        assert!(sf.error().is_none());
        // outside a set: the layer is off, the text panel keeps the error
        let mut off = SetFlowLayer::with_demo(None);
        off.step(GS_CSS as u8, true, &on, &Ladder::default(), &Proc::default());
        assert!(!off.active() && off.error().is_none());
    }

    fn quads(sf: &mut SetFlowLayer) -> usize {
        let mut b = Batch::with_capacity(256);
        let mut a = Atlas::new();
        b.begin();
        sf.draw(&mut b, &mut a);
        b.finish(false);
        b.frame.quads.len()
    }

    /// The panel is for the menus only: a drop seen in a fight scene draws nothing.
    #[test]
    fn menus_only() {
        let on = Online { mode: melee_modes::tu::slippi_online::MODE_DIRECT, z_hold: 30, ..Online::default() };
        let l = lad(Flow::Guided);
        let p = rejoin();
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &on, &l, &p);
        assert!(sf.conn_up(), "the select: the panel");
        assert!(quads(&mut sf) > 0);
        sf.presented(GS_VS as u8, 10);
        sf.step(GS_VS as u8, false, &on, &l, &p);
        assert!(!sf.conn_up(), "a fight: no panel");
        assert!(!sf.active());
        assert_eq!(quads(&mut sf), 0);
    }
}
