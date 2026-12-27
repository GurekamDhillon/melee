//! The set-flow screens' native layer (set-flow screens plan, Task 7): harness-owned (a field of `RetailPlay`, never a
//! static, never in the arena), drawn through the gd-ui host renderer like the settings overlay: with UI mods into
//! their batch (`PresHost::present_with`, before the settings overlay), else into the [`Shared`] batch built once at
//! boot, which the settings overlay draws into too. One frame, one draw call either way.
//!
//! Once per logic tick ([`SetFlowLayer::tick`]) it reads the select's host cells (`ONLINE`, `LADDER`, `PROC`), keeps
//! its flow (`flow_of` with the last one), settles the optimistic move (`opt_tick` on `OPT`) and the set log
//! (`log_observe`). Outside the online select's CSS / SSS it does nothing and draws nothing. It never writes the game:
//! the select's own code reads the cells; this only draws over it.
//!
//! The strike board (Task 9, [`board`]) takes over the online stage select in a guided set's stage steps; the
//! character select of the guided and ladder flows draws its strip, stamps and "LOCK IN?" over the vanilla select
//! (Task 10, [`css`]); the connection panel (Task 13, [`conn`]) sits over any of them, and a set's connection error in
//! its look (Task 14); the fallback shows the strip and one status plate (Task 14, [`plate`]); the set flows' one Z
//! prompt sits at the select's foot. The other screens still draw the skeleton's placeholder (the 4:3 band's outline
//! and the score strip's plates). `MELEE_SETFLOW_DEMO=01..18` (not in real-net builds) writes the mockups'
//! states to the cells every tick
//! and draws over whatever scene shows; `MELEE_SETFLOW_SHOT=<png>` rasters the UI frame once the demo settled
//! (`MELEE_SETFLOW_SHOT_SIZE=1280x720|1920x1080`, `MELEE_SETFLOW_SHOT_ASPECT=wide|4:3`).
pub mod board;
pub mod cards;
pub mod conn;
pub mod css;
pub mod demo;
pub mod look;
pub mod motion;
pub mod paint;
pub mod plate;
pub mod scene;
pub mod tune;

use melee_gx::ui::{Atlas, AtlasRect, UiFrame};
use melee_modes::tu::setflow::{flow_of, one_way_at, screen_for, screens, seq_game, Flow, Local, OneWay};
use melee_modes::tu::setflow_opt::{opt_tick, project, Settle, OPT};
use melee_modes::tu::setflow_view::{log_observe, Card, CardKind, SetLog, SetScreen, INTRO_FRAMES};
use melee_modes::tu::slippi_css::{Ladder, Online, ONLINE_STAGES};
use melee_modes::tu::slippi_proc::{Proc, ProcReq, PF_OFF, PH_PROCEDURE, PS_BAN, PS_PICK, PS_STRIKE, TL_BANNED, TL_STRUCK};
use std::sync::atomic::{AtomicBool, Ordering};

/// The select->match transition has begun (`retail_flow::transition_begin("select->match")`, the in-window match
/// start): the layer covers every scene from here to the first presented VS frame (Task 12). Host state, never
/// rewound; cleared by the layer at the VS scene (or after [`TO_MATCH_MAX`] ticks without one).
static TO_MATCH: AtomicBool = AtomicBool::new(false);

/// Ticks the cover waits for the VS scene after `to_match` before it lets go (a match start that never came).
const TO_MATCH_MAX: u32 = 600;

/// The in-window match start began (`transition_begin("select->match")`).
pub fn note_to_match() {
    TO_MATCH.store(true, Ordering::Relaxed);
}

/// Presents logged in the VS scene after a match start (the audit's "no fight frame touched").
const VS_LOGGED: u8 = 3;

/// A game is played again under the same number (pure, tested): `(games_ended, games_excluded)` before and now, and
/// whether the last game ended here had a winner. A game ended with no winner (a desync or a drop: Slippi plays it
/// again) or a game the site excluded.
pub fn replayed(prev: (u32, u32), now: (u32, u32), last_won: bool) -> bool {
    now.1 > prev.1 || (now.0 > prev.0 && !last_won)
}

/// This client's own lock-in lines (cover audit): the select's (`slippi_css::lock_tail`), the guided ready's
/// (`slippi_css::inputs`), the procedure's record (`ladder_ranked::note_locked`). Not the opponent's
/// (`the opponent locked in`), not `both locked in`, not play_net's peer line.
const MY_LOCK_LINES: [&str; 3] = ["online css: locked in fighter ", "online css: procedure: ready: locked in by itself", ": locked in (game "];

/// The cover's violations in a run's log with `MELEE_SETFLOW_PRESENT_LOG=1` (pure, tested; Task 12 Step 5), keyed on
/// the presented frame's scene, never the sequence's screen (one_way turns a late CSS into the Waiting card):
/// - between this client's lock-in ([`MY_LOCK_LINES`]) and the first VS present: a CSS, SSS or menu-scene present
///   uncovered;
/// - game 1 (until the first `: scene vs (` line): a CSS-scene present uncovered after a board present;
/// - a VS-scene present the layer covered (a fight frame touched).
pub fn cover_audit(log: &str) -> Vec<String> {
    let mut v = Vec::new();
    let (mut locked, mut board, mut game) = (false, false, 1u32);
    for line in log.lines() {
        if line.contains(": scene vs (") {
            board = false;
            game += 1;
            continue;
        }
        if MY_LOCK_LINES.iter().any(|m| line.contains(m)) {
            locked = true;
            continue;
        }
        let Some(rest) = line.split("setflow: present tick ").nth(1) else { continue };
        let f: Vec<&str> = rest.split_whitespace().collect();
        // T scene K screen S cover C
        if f.len() < 7 {
            continue;
        }
        let (tick, scene, screen, cover) = (f[0], f[2].parse::<u32>().unwrap_or(u32::MAX), f[4], f[6] == "1");
        if scene == melee_types::GS_VS {
            locked = false;
            if cover {
                v.push(format!("tick {tick}: a VS-scene frame covered (a fight frame touched)"));
            }
            continue;
        }
        let menuish = matches!(scene, melee_types::GS_CSS | melee_types::GS_SSS | melee_types::GS_MENU);
        if locked && menuish && !cover {
            v.push(format!("tick {tick}: scene {scene} presented uncovered between the lock-in and the VS scene"));
        }
        if screen == "Board" {
            board = true;
        } else if game == 1 && board && scene == melee_types::GS_CSS && !cover {
            v.push(format!("tick {tick}: game 1's select presented again after the board"));
        }
    }
    v
}
use melee_modhost::ui::cmd::{self, Batch, Pen};

/// The disc pictures (fighter portraits, stage icons) uploaded to the atlas on first use (`Atlas::alloc` / `put`), by
/// key. The atlas has no free: a picture stays for the process. Filled by the drawing tasks.
#[derive(Default)]
pub struct ArtCache {
    pics: Vec<(u32, AtlasRect)>,
    /// Keys the disc had no picture for (or the atlas had no room): asked once.
    missing: Vec<u32>,
    /// The fighter pictures drawn as the DISC ART frame, logged once each: (side, external id).
    fell_back: Vec<(usize, Option<u8>)>,
}

/// Why a fighter's picture is the DISC ART frame (pure, tested): the log line's words.
pub fn fallback_line(side: usize, ext: Option<u8>, ck: i32) -> String {
    let who = if side == 0 { "my" } else { "the opponent's" };
    match ext {
        None => format!("setflow: art: {who} fighter is not known yet: DISC ART frame"),
        Some(e) if ck < 0 => format!("setflow: art: {who} fighter {e} has no port kind: DISC ART frame"),
        Some(e) => format!("setflow: art: {who} fighter {e} (kind {ck}) has no portrait from the disc: DISC ART frame"),
    }
}

impl ArtCache {
    /// A fighter picture fell back to the DISC ART frame: one log line per side and fighter.
    pub fn note_fallback(&mut self, side: usize, ext: Option<u8>) {
        if !self.fell_back.contains(&(side, ext)) {
            self.fell_back.push((side, ext));
            eprintln!("{}", fallback_line(side, ext, ext.map_or(-1, cards::portrait_ck)));
        }
    }

    /// Stage `id`'s icon (`which` 0), preview (1) or name plate (2) in the atlas, uploaded on first use; None where
    /// the disc has none (the caller draws the flat DISC ART frame). Memory only: nothing is written anywhere.
    pub fn stage(&mut self, a: &mut Atlas, id: u16, which: i32) -> Option<AtlasRect> {
        let key = (1u32 << 24) | ((which as u32 & 0xFF) << 16) | id as u32;
        if let Some(&(_, r)) = self.pics.iter().find(|(k, _)| *k == key) {
            return Some(r);
        }
        if self.missing.contains(&key) {
            return None;
        }
        let r = melee_modhost::ui::stage_art::get(id, which).and_then(|pic| {
            let (w, h) = (u16::try_from(pic.w).ok()?, u16::try_from(pic.h).ok()?);
            if w == 0 || h == 0 || pic.rgba.len() < pic.w as usize * pic.h as usize * 4 {
                return None;
            }
            let r = a.alloc(w, h)?;
            a.put(r, &pic.rgba);
            Some(r)
        });
        match r {
            Some(r) => self.pics.push((key, r)),
            None => self.missing.push(key),
        }
        r
    }

    /// Fighter `ext`'s (the external id the site and the select use) CSS portrait in the atlas, uploaded on first use.
    /// `fighter_art` is keyed by the port `CharacterKind`, so the id goes through `ExtToPortCKind` first (agy #3).
    /// None where the disc has none (the caller draws the flat DISC ART frame).
    pub fn fighter(&mut self, a: &mut Atlas, ext: u8) -> Option<AtlasRect> {
        let ck = cards::portrait_ck(ext);
        if ck < 0 {
            return None;
        }
        let key = (2u32 << 24) | (ck as u32 & 0xFFFF);
        if let Some(&(_, r)) = self.pics.iter().find(|(k, _)| *k == key) {
            return Some(r);
        }
        if self.missing.contains(&key) {
            return None;
        }
        let r = melee_modhost::ui::fighter_art::get(ck, 1).and_then(|pic| {
            let (w, h) = (u16::try_from(pic.w).ok()?, u16::try_from(pic.h).ok()?);
            if w == 0 || h == 0 || pic.rgba.len() < pic.w as usize * pic.h as usize * 4 {
                return None;
            }
            let r = a.alloc(w, h)?;
            a.put(r, &pic.rgba);
            Some(r)
        });
        match r {
            Some(r) => self.pics.push((key, r)),
            None => self.missing.push(key),
        }
        r
    }
}

/// The demo's shot: where, the image size, and whether it was taken.
struct Shot {
    path: String,
    w: u32,
    h: u32,
    done: bool,
}

/// Demo ticks before the shot (the fixtures reach their state in their first ticks).
const SHOT_AT: u32 = 30;

pub struct SetFlowLayer {
    flow: Flow,
    log: SetLog,
    /// The tile the cursor is on (the board's laid-out tiles; `slippi_proc::BOARD_HOVER`, or the demo's).
    hover: usize,
    /// The stage the board's question is up for (`slippi_proc::BOARD_CONFIRM`, or the demo's).
    ask: Option<u16>,
    /// The strike board this tick (a guided set's stage step on the stage select), and what it draws.
    board: Option<board::BoardData>,
    /// The character select's pieces this tick (a guided or ladder set on the online CSS).
    css: Option<css::CssData>,
    /// The select's "LOCK IN?" is up on my door (`slippi_css::CSS_CONFIRM`, or the demo's).
    css_ask: bool,
    /// Frames since each stamp (`[me, opponent]`) turned LOCKED IN (`u16::MAX`: not locked).
    stamp_t: [u16; 2],
    /// Ticks the select's pieces have shown (the first sight of a stamp drops nothing).
    css_frames: u32,
    /// Frames since each tile (`ONLINE_STAGES` slot) was struck or banned (`u16::MAX`: open), for the slash's slam.
    slash: [u16; 6],
    /// Ticks the board has shown (the first sight of struck tiles slams nothing).
    board_frames: u32,
    /// The intro card the sequence asks for (Task 12's `screen_for`; a demo's). The set-over card needs none: it shows
    /// on the site's `LP_OVER`.
    card_kind: Option<CardKind>,
    /// The card this tick (Task 11), and what it draws: it covers every other piece.
    card: Option<cards::CardData>,
    /// Frames since the intro card's score turned counted (Counting to Score); `u16::MAX`: none.
    score_tick: u16,
    /// The set sequence (Task 12): what this client knows beyond the site's cell (`tick` reads it from the host cells;
    /// `declared` is completed in `step` from `OPT` and the cell), the one-way state, the counted score's frames, and
    /// the screen this tick.
    local: Local,
    seq: OneWay,
    score_frames: u16,
    screen: (SetScreen, Option<CardKind>),
    /// `(games_ended, games_excluded)` last seen: a rise without a winner, or an exclusion, replays the game.
    seen: (u32, u32),
    /// Ticks since `to_match` with no VS scene.
    to_match_ticks: u32,
    /// VS-scene presents logged since the select (`MELEE_SETFLOW_PRESENT_LOG`).
    vs_log_left: u8,
    present_log: bool,
    /// The game whose board exit the layer holds (`slippi_proc::BOARD_HOLD`; 0: none), published by `set_hold`.
    hold: u8,
    /// Frames left of the set intro card.
    #[allow(dead_code)]
    intro_frames: u16,
    /// The connection wait's whole length (the first `secs` seen for this wait).
    conn_total: i16,
    /// The connection panel this tick (Task 13), drawn over every other piece; its ticks shown.
    conn: Option<conn::ConnData>,
    conn_frames: u32,
    /// A set flow's connection error this tick (Task 14), drawn in the connection panel's look over every other piece.
    err: Option<conn::ErrData>,
    /// The fallback's status plate this tick (Task 14), on the select.
    plate: Option<plate::PlateData>,
    plate_frames: u32,
    /// The set flows' one Z prompt this tick (`setflow_view::prompt`).
    prompt: melee_modes::tu::setflow_view::Prompt,
    art: ArtCache,
    /// The set's fighters last known (`[mine, theirs]`, external ids): the cells lose them between the lock-in and the
    /// match, and a rematch select starts without the opponent's until they lock in (Dec 9: DISC ART frames).
    chars: [Option<u8>; 2],
    /// Whose set `chars` are (the opponent's code and name): another set's never shows (agy rv54: a new set entered
    /// with no select frame off the flow between).
    chars_of: (melee_modes::tu::slippi_css::Text<16>, melee_modes::tu::slippi_css::Text<32>),
    /// The set-over card came: leaving the select after it ends the set's fighters (a rematch with the same opponent
    /// starts unknown; agy rv55).
    over_seen: bool,
    /// A demo shows the full intro card (`MELEE_SETFLOW_BIG_CARD=1`); the live set flow always the tiny plate.
    big_card: bool,
    /// Drawing this tick (a set flow on the online select).
    on: bool,
    demo: Option<u8>,
    demo_frame: u32,
    shot: Option<Shot>,
    /// Quads of the last draw (log / tests).
    pub last_quads: usize,
    /// The in-scene screens (`scene.rs`): the select scene draws this piece; the overlay leaves it out. Built on the
    /// first tick (never in a test that does not tick a select).
    inscene: Option<scene::Composer>,
    pub inscene_piece: Option<scene::Piece>,
}

/// The cards' fighters `[mine, theirs]` (external ids): the procedure's, else the select's own lock-in and the
/// opponent's (a ladder set has no procedure: Dec 9 live test, both portraits fell back to the players' initials).
pub fn card_chars(p: &Proc, o: &Online) -> [Option<u8>; 2] {
    [p.my_char.or(o.lock.map(|l| l.0)), p.opp_char.or(o.theirs_char)]
}

/// The set's fighters with this tick's (pure, tested): a fighter known now replaces the one kept; one not known now
/// keeps the last (the select's cells are cleared between the lock-in and the match).
pub fn latch_chars(kept: [Option<u8>; 2], now: [Option<u8>; 2]) -> [Option<u8>; 2] {
    [now[0].or(kept[0]), now[1].or(kept[1])]
}

/// The intro card's game being played shows its stage once the select knows it: the stage the loser picked, else the
/// two lock-ins' in Slippi's port order (the lower port's stage wins, `slippi_np::online_scene`; agy rv53 #4); its
/// disc picture and name instead of an empty row.
pub fn with_stage_now(card: Card, o: &Online) -> Card {
    let Card::Intro { kind, game_no, score, mut games } = card else { return card };
    let i = usize::from(game_no.saturating_sub(1));
    if let Some(slot) = games.get_mut(i).filter(|g| g.is_none()) {
        let (first, second) = if o.local_index == 0 { (o.lock_stage, o.theirs_stage) } else { (o.theirs_stage, o.lock_stage) };
        *slot = o.chose_stage.or(first).or(second);
    }
    Card::Intro { kind, game_no, score, games }
}

/// The online select's scenes: its CSS and its SSS (the set flow's screens live there and nowhere else).
pub fn in_select(scene: u8, online: bool) -> bool {
    online && (scene as u32 == melee_types::GS_CSS || scene as u32 == melee_types::GS_SSS)
}

/// Whether `scene` is the online select's, by the flag that belongs to it: the CSS's (`slippi_css::active`, cleared by
/// `css_decide` as it leaves for the stage select) on the CSS, the stage select's own (`slippi_css::on_sss`) on the SSS.
pub fn select_flag(scene: u8, css_on: bool, sss_on: bool) -> bool {
    match scene as u32 {
        melee_types::GS_CSS => css_on,
        melee_types::GS_SSS => sss_on,
        _ => false,
    }
}

impl SetFlowLayer {
    /// The layer, with the demo and its shot from the environment (none in a real-net build).
    pub fn new() -> SetFlowLayer {
        let mut l = SetFlowLayer::with_demo(demo::from_env());
        if l.demo.is_some() {
            l.big_card = std::env::var("MELEE_SETFLOW_BIG_CARD").is_ok_and(|v| v.trim() == "1");
            l.shot = std::env::var("MELEE_SETFLOW_SHOT").ok().filter(|p| !p.is_empty()).map(|path| {
                let (w, h) = std::env::var("MELEE_SETFLOW_SHOT_SIZE").ok().and_then(|v| shot_size(&v)).unwrap_or((1280, 720));
                let four3 = std::env::var("MELEE_SETFLOW_SHOT_ASPECT").is_ok_and(|v| v.trim() == "4:3");
                // 4:3: the image is the band alone (as tall, 4:3 wide); wide: the window, the band centred in it
                let w = if four3 { h * 4 / 3 } else { w };
                Shot { path, w, h, done: false }
            });
            eprintln!("setflow: TEST: demo {:02} (MELEE_SETFLOW_DEMO): the mockup's state in the select's cells every tick, drawn over any scene", l.demo.unwrap());
        }
        l.inscene = Some(scene::Composer::from_env());
        l
    }

    /// The in-scene screens' tick (`scene.rs`): after the layer's pieces are known (or gone).
    fn inscene_tick(&mut self) {
        let Some(c) = self.inscene.as_mut() else { return };
        let on = self.on;
        let card = self.card.as_ref().filter(|_| on);
        let board = self.board.as_ref().filter(|_| on);
        let css = self.css.as_ref().filter(|_| on);
        let hover_stage = board.map(|b| b.view.hovered).filter(|&h| h != 0);
        let inp = scene::Input { card, board, css, chars: self.chars, hover_stage };
        self.inscene_piece = c.tick(&inp);
    }

    pub fn with_demo(demo: Option<u8>) -> SetFlowLayer {
        SetFlowLayer {
            flow: Flow::Off,
            log: SetLog::default(),
            hover: 0,
            ask: None,
            board: None,
            css: None,
            css_ask: false,
            stamp_t: [u16::MAX; 2],
            css_frames: 0,
            slash: [u16::MAX; 6],
            board_frames: 0,
            card_kind: None,
            card: None,
            local: Local::default(),
            seq: OneWay::default(),
            score_frames: 0,
            screen: (SetScreen::Css, None),
            seen: (0, 0),
            to_match_ticks: 0,
            vs_log_left: 0,
            hold: 0,
            present_log: std::env::var("MELEE_SETFLOW_PRESENT_LOG").is_ok_and(|v| v.trim() == "1"),
            score_tick: u16::MAX,
            intro_frames: 0,
            conn_total: 0,
            conn: None,
            conn_frames: 0,
            err: None,
            plate: None,
            plate_frames: 0,
            prompt: melee_modes::tu::setflow_view::Prompt::None,
            art: ArtCache::default(),
            chars: [None; 2],
            chars_of: Default::default(),
            over_seen: false,
            big_card: false,
            on: false,
            demo,
            demo_frame: 0,
            shot: None,
            last_quads: 0,
            inscene: None,
            inscene_piece: None,
        }
    }

    /// Once per logic tick, on the game thread. `scene`: the minor scene kind (`GameSceneKind`).
    pub fn tick(&mut self, scene: u8) {
        if let Some(n) = self.demo {
            if self.demo_frame == 0 {
                melee_modes::tu::slippi_css::set_user("KESTREL", "KEST#1");
            }
            let l = demo::write(n, self.demo_frame);
            self.demo_frame = self.demo_frame.saturating_add(1);
            self.hover = l.hover;
            self.ask = l.ask;
            self.css_ask = l.css_ask;
            if l.intro {
                self.intro_frames = INTRO_FRAMES;
            }
            self.card_kind = l.card;
            self.conn_total = l.conn_total;
        }
        let online = select_flag(scene, melee_modes::tu::slippi_css::active(), melee_modes::tu::slippi_css::on_sss());
        // a game played again under its number: the sequence starts that game over (atomics only: cheap in a fight)
        let now = (crate::ladder_client::games_ended(), crate::retail_flow::ladder_ranked::games_excluded());
        let seen = self.seen;
        self.replay_seen(seen, now, crate::ladder_client::last_game_won());
        // the select->match transition: from `transition_begin` to the VS scene
        let vs = scene as u32 == melee_types::GS_VS;
        // the match start: the select scene's render object for the in-scene screens is gone with its scene
        {
            static SAID: AtomicBool = AtomicBool::new(false);
            if vs && self.inscene.is_some() && !SAID.swap(true, Ordering::Relaxed) {
                let ok = unsafe { melee_modes::tu::select_scene::leak_check() };
                let (made, freed) = melee_modes::tu::select_scene::leak_counts();
                eprintln!("setflow: in-scene render objects at the match start: {} (made {made}, freed {freed})", if ok && made == freed { "all freed with their selects" } else { "LEAKED" });
            } else if !vs {
                SAID.store(false, Ordering::Relaxed);
            }
        }
        if vs || !TO_MATCH.load(Ordering::Relaxed) {
            TO_MATCH.store(false, Ordering::Relaxed);
            self.local.to_match = false;
            self.to_match_ticks = 0;
        } else {
            if !self.local.to_match && self.flow != Flow::Off {
                // the first presents of the VS scene after this match start go to the present log
                self.vs_log_left = VS_LOGGED;
            }
            self.local.to_match = true;
            self.to_match_ticks += 1;
            if self.to_match_ticks > TO_MATCH_MAX {
                eprintln!("setflow: the match start never reached the VS scene in {TO_MATCH_MAX} ticks: the cover lets go");
                TO_MATCH.store(false, Ordering::Relaxed);
                self.local.to_match = false;
            }
        }
        // nothing read outside the select and the transition (the cells' locks are not taken in a fight)
        if self.demo.is_none() && !in_select(scene, online) && !(self.local.to_match && self.flow != Flow::Off) {
            self.on = false;
            self.inscene_tick();
            return;
        }
        let o = melee_modes::tu::slippi_css::ONLINE.with(|o| o.clone());
        let lad = melee_modes::tu::slippi_css::LADDER.with(|l| *l);
        let p = melee_modes::tu::slippi_proc::PROC.with(|p| *p);
        if self.demo.is_none() {
            self.hover = melee_modes::tu::slippi_proc::BOARD_HOVER.load(core::sync::atomic::Ordering::Relaxed) as usize;
            self.ask = melee_modes::tu::slippi_proc::BOARD_CONFIRM.with(|c| c.ask);
            self.css_ask = melee_modes::tu::slippi_css::CSS_CONFIRM.with(|c| c.confirm.ask.is_some());
            // the sequence's host cells: my lock-in (the select's `o.lock`, the session's `local_ready`), g2lock's
            // stale ready (a game ended here, not counted yet); `declared` is completed in `step`
            self.local.locked = o.lock.is_some() || o.local_ready;
            self.local.opp_locked = o.remote_ready;
            self.local.declared = false;
            self.local.game_over_here = crate::retail_flow::ladder_ranked::game_over_here();
        }
        // the demo draws over whatever scene shows (it does not drive the game to the online select): its board as on
        // the stage select, its character select as on the CSS
        let (scene, online) = match self.demo {
            Some(n) => (demo::scene(n), true),
            None => (scene, online),
        };
        self.step(scene, online, &o, &lad, &p);
        self.inscene_tick();
    }

    /// The tick's logic over the cells' values (pure of the game: tested).
    fn step(&mut self, scene: u8, online: bool, o: &Online, lad: &Ladder, p: &Proc) {
        let select = in_select(scene, online);
        // the transition to the match (Task 12): every scene from `to_match` to the VS scene, covered
        let to_match = self.local.to_match && scene as u32 != melee_types::GS_VS && self.flow != Flow::Off;
        if !select && !to_match {
            if self.over_seen {
                self.over_seen = false;
                self.chars = [None; 2];
                self.chars_of = Default::default();
            }
            self.on = false;
            self.board = None;
            self.css = None;
            self.card = None;
            self.conn = None;
            self.clear_select();
            self.set_hold(0);
            return;
        }
        if select {
            self.flow = flow_of(o, lad, p, self.flow);
        }
        self.on = self.flow != Flow::Off;
        if !self.on {
            // no set: the next set's fighters start unknown
            self.chars = [None; 2];
            self.board = None;
            self.css = None;
            self.card = None;
            self.conn = None;
            self.clear_select();
            self.set_hold(0);
            return;
        }
        // (the optimistic move and the set log settle on the select only)
        let (opt, settle) = OPT.with(|x| {
            let st = if select { opt_tick(x, p) } else { Settle::Idle };
            (*x, st)
        });
        if select {
            log_observe(&mut self.log, p);
        }
        self.intro_frames = self.intro_frames.saturating_sub(1);
        if self.demo.is_none() {
            // a declaration the site refused: the select is the sequence's again (the one-way state lets it back)
            if settle == Settle::RolledBack && opt.shake_id == 0 {
                self.seq.reached = 0;
            }
            self.sequence(scene, o, lad, p, &opt);
        }
        self.card_step(o, lad, p, &opt);
        if !select {
            self.board = None;
            self.css = None;
            self.conn = None;
            self.clear_select();
            return;
        }
        self.conn_step(o, lad, p, &opt);
        self.err_step(o, lad, p, &opt);
        self.plate_step(scene, o, lad, p, &opt);
        self.prompt = melee_modes::tu::setflow_view::prompt(self.flow, lad);
        // the strike board: a guided set's stage step, on the stage select it takes over
        let stage_step = p.phase == PH_PROCEDURE && matches!(p.step, PS_STRIKE | PS_BAN | PS_PICK);
        self.css_step(scene, o, lad, p, &opt);
        // (a ladder set's stage pick too: the site's stage rule, written by ladder_pick.rs as a guided pick step; a ladder
        // set without the rule never has a guided cell)
        let ladder_pick = self.flow == Flow::Ladder && p.ladder_pick && p.front == melee_modes::tu::slippi_proc::PF_GUIDED;
        if !(self.flow == Flow::Guided || ladder_pick) || !stage_step || scene as u32 != melee_types::GS_SSS {
            self.board = None;
            self.board_frames = 0;
            self.slash = [u16::MAX; 6];
            return;
        }
        let sh = project(p, &opt);
        let mut view = melee_modes::tu::setflow_view::board(&sh, &opt, &self.log, self.hover);
        view.asking = self.ask.filter(|_| view.mine);
        // the slash's slam: from the tick a tile turns struck / banned in the shown state; the board's first sight of
        // a tile already out slams nothing
        for (k, id) in ONLINE_STAGES.iter().enumerate() {
            let out = view.tiles[..view.n].iter().any(|t| t.id == *id && (matches!(t.look, TL_STRUCK | TL_BANNED) || ladder_pick && t.look == melee_modes::tu::slippi_proc::TL_WON));
            self.slash[k] = match (out, self.slash[k]) {
                (false, _) => u16::MAX,
                (true, u16::MAX) if self.board_frames == 0 => motion::frames(motion::Motion::Slash),
                (true, u16::MAX) => 0,
                (true, t) => t.saturating_add(1).min(motion::frames(motion::Motion::Slash)),
            };
        }
        let me = melee_modes::tu::slippi_css::user().0;
        let strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        self.board = Some(board::BoardData { view, strip, log: self.log, step: p.step, slash: self.slash, frame: self.board_frames, note: board::board_note(p), strike_won: ladder_pick });
        self.board_frames = self.board_frames.saturating_add(1);
    }

    /// The set sequence (Task 12): `screen_for` over the cell and [`Local`], through `one_way`; the counted score's
    /// frames, the board exit's hold (`slippi_proc::BOARD_HOLD`) and the card to show. Never the projection.
    fn sequence(&mut self, scene: u8, o: &Online, lad: &melee_modes::tu::slippi_css::Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        let mut l = self.local;
        l.declared |= matches!(opt.mv, Some(ProcReq::Declare { .. })) || p.my_char.is_some();
        // a set without a procedure has no game number in the cell: the select's games played
        // (a ladder set's stage pick writes a cell only while it is on: its flow keeps the select's count, so the sequence
        // never sees the game number change under it)
        // (and never behind the site's score: a re-dial's new session counts from 0; set 13, Dec 12)
        let game_no = if p.front != PF_OFF && !p.ladder_pick { p.game_no } else { melee_modes::tu::setflow_view::set_game_no(o, lad) };
        let g = seq_game(game_no, l);
        // (the between-games wait runs on the ladder's own select, whose count is 0 and the site may not have counted
        // the last game yet: the game number holds there, never a dip that replays the score card on the way back)
        let g = if lad.phase == melee_modes::tu::slippi_css::LP_REJOIN { g.max(self.seq.game_no) } else { g };
        // the safety net: in the flows without the procedure's game number, a game number that went back is the select's
        // count restarting, never a stale cell (the procedure's), so the sequence starts over at it once, logged, rather
        // than covering the select with the Waiting card for the rest of the game
        if (p.front == PF_OFF || p.ladder_pick) && g < self.seq.game_no {
            eprintln!("setflow: the select's game count went back ({} -> {g}): the sequence starts over at game {g}", self.seq.game_no);
            self.seq = OneWay { game_no: g, reached: 0 };
        }
        if g > self.seq.game_no {
            // a new game: its counted score has shown nothing yet
            self.score_frames = 0;
        }
        l.score_frames = self.score_frames;
        let raw = screen_for(self.flow, p.phase, game_no, p.step, p.opp_char.is_some(), l);
        // a wait outside the procedure's steps (a drop between games) is rank-neutral (`one_way_at`)
        let out = one_way_at(&mut self.seq, g, p.phase, p.step, raw);
        if out == (SetScreen::Card, Some(CardKind::Score)) {
            self.score_frames = self.score_frames.saturating_add(1);
        }
        self.screen = out;
        // game 2+: the select goes to the board only once the counted score has shown (fix round 1: never on the
        // screen alone, which a wait can hold for the whole game)
        // (any set flow: while the game is uncounted the front is pending, and the counted cell's first frame must
        // find the hold already up; only guided_css reads it)
        let hold = g >= 2 && (l.game_over_here || self.score_frames < INTRO_FRAMES);
        self.set_hold(if hold { g } else { 0 });
        let kind = match out {
            (SetScreen::Card, k) => Some(k.unwrap_or(CardKind::Waiting)),
            // the way to the board from the select: the card that was up stays until the stage select shows
            (SetScreen::Board, _) if scene as u32 != melee_types::GS_SSS => Some(self.card_kind.unwrap_or(CardKind::Waiting)),
            _ => None,
        };
        self.show_card(kind);
    }

    /// Hold game `g`'s board exit (0: none): the layer's own value, published to `slippi_proc::BOARD_HOLD` (not in
    /// unit tests: the static is shared by every test thread).
    fn set_hold(&mut self, g: u8) {
        self.hold = g;
        #[cfg(not(test))]
        melee_modes::tu::slippi_proc::BOARD_HOLD.store(g, Ordering::Relaxed);
    }

    /// The board exit this layer holds (`slippi_proc::board_held`'s value).
    pub fn held(&self) -> u8 {
        self.hold
    }

    /// The sequence's screen this tick.
    pub fn screen(&self) -> (SetScreen, Option<CardKind>) {
        self.screen
    }

    /// The card is up: it covers the whole frame (the select, the stage select, the match start's scenes).
    pub fn covering(&self) -> bool {
        self.on && self.card.is_some()
    }

    /// `(games_ended, games_excluded)` moved from `prev` to `now`: a game played again under its number restarts the
    /// sequence (a desync or a drop with no winner, an excluded game). Otherwise one_way keeps the replayed game's
    /// select covered as Waiting.
    pub fn replay_seen(&mut self, prev: (u32, u32), now: (u32, u32), last_won: bool) {
        if replayed(prev, now, last_won) {
            eprintln!("setflow: game {} is played again (no winner, or excluded): the sequence starts it over", self.seq.game_no);
            self.seq = OneWay::default();
            self.score_frames = 0;
        } else if now.0 > prev.0 && self.flow != Flow::Off && self.seq.game_no != 0 {
            // a game won here: the next game's board exit is held from the select's first frame (the layer's first
            // tick there comes after the select's inputs)
            self.set_hold(self.seq.game_no.saturating_add(1));
        }
        self.seen = now;
    }

    /// A frame was presented with `scene` (the frame's scene kind): the first VS present ends the transition's cover.
    /// With `MELEE_SETFLOW_PRESENT_LOG=1`, one line per present while the set flow is on (the cover audit's input).
    pub fn presented(&mut self, scene: u8, tick: u64) {
        let vs = scene as u32 == melee_types::GS_VS;
        // while the layer is on or the match start runs; then the first VS presents after that start
        let line = if vs { self.vs_log_left > 0 } else { self.on || self.local.to_match };
        if self.present_log && line {
            let screen = if vs { "Fight".to_string() } else if self.on { format!("{:?}", self.screen.0) } else { "Off".to_string() };
            eprintln!("setflow: present tick {tick} scene {scene} screen {screen} cover {}", u8::from(self.covering()));
        }
        if vs {
            if self.on || self.card.is_some() {
                eprintln!("setflow: tick {tick}: the match scene is on screen: the set-flow layer is down");
            }
            self.vs_log_left = self.vs_log_left.saturating_sub(1);
            if self.local.to_match {
                TO_MATCH.store(false, Ordering::Relaxed);
                self.local.to_match = false;
            }
            self.on = false;
            self.card = None;
            self.board = None;
            self.css = None;
            self.conn = None;
            self.clear_select();
        }
    }

    /// Show the intro card of `kind` (None: no intro card). The sequence (Task 12) and the demos call it; the set-over
    /// card needs no call (the site's `LP_OVER`).
    pub fn show_card(&mut self, kind: Option<CardKind>) {
        self.card_kind = kind;
    }

    /// The card (Task 11): `setflow_view::card` over the cells, with the score's tick when Counting turns to Score.
    fn card_step(&mut self, o: &Online, lad: &Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        // another opponent's set drops the fighters; the cells' names going empty (the set closed while the results
        // were up) do not, so the set-over card keeps its portraits (agy rv55)
        let key = (lad.code, lad.name);
        if key != Default::default() && key != self.chars_of {
            if self.chars_of != Default::default() {
                self.chars = [None; 2];
            }
            self.chars_of = key;
        }
        self.chars = latch_chars(self.chars, card_chars(p, o));
        let sh = project(p, opt);
        let card = melee_modes::tu::setflow_view::card(self.flow, lad, o, &sh, &self.log, self.card_kind);
        if matches!(card, Card::Over { .. }) {
            self.over_seen = true;
        }
        if card == Card::None {
            self.card = None;
            self.score_tick = u16::MAX;
            return;
        }
        let was_counting = matches!(self.card.map(|d| d.card), Some(Card::Intro { kind: CardKind::Counting, .. }));
        let end = motion::frames(motion::Motion::ScoreTick);
        self.score_tick = match card {
            Card::Intro { kind: CardKind::Score, .. } if was_counting => 0,
            _ if self.score_tick == u16::MAX => u16::MAX,
            _ => self.score_tick.saturating_add(1).min(end),
        };
        let me = melee_modes::tu::slippi_css::user().0;
        let mut strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        strip.opp = melee_modes::tu::setflow_view::opp_name(lad, o);
        let frame = self.card.map_or(0, |d| d.frame.saturating_add(1));
        if let Card::Over { won: None, .. } = card {
            let was = matches!(self.card, Some(d) if matches!(d.card, Card::Over { .. }) && d.word == lad.word);
            if lad.word == melee_modes::tu::slippi_css::OverWord::Counted && !was {
                eprintln!("setflow: set over: the site counted the set ({}-{}) but gave no winner: the score without one", lad.wins[0], lad.wins[1]);
            }
        }
        let card = with_stage_now(card, o);
        self.card = Some(cards::CardData {
            card,
            strip,
            chars: self.chars,
            board: screens(self.flow).board,
            tick: self.score_tick,
            frame,
            word: lad.word,
            note: lad.note,
            tiny: !self.big_card,
        });
    }

    /// The connection panel (Task 13): `setflow_view::conn` over the cells, on the select only; the wait's length is
    /// the first seconds seen for it (a demo gives its own).
    fn conn_step(&mut self, o: &Online, lad: &Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        let sh = project(p, opt);
        let Some(view) = melee_modes::tu::setflow_view::conn(self.flow, o, lad, &sh) else {
            if self.conn.is_some() {
                eprintln!("setflow: connection panel down");
            }
            self.conn = None;
            self.conn_frames = 0;
            if self.demo.is_none() {
                self.conn_total = 0;
            }
            return;
        };
        let secs = conn::clock(&view, lad);
        if let Some(s) = secs {
            if self.conn_total < s {
                self.conn_total = s;
            }
        }
        if self.conn.is_none() {
            eprintln!("setflow: connection panel up ({}, {:?} s)", if view.me_dropped { "I dropped" } else { "the opponent dropped" }, secs);
        }
        let me = melee_modes::tu::slippi_css::user().0;
        let mut strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        strip.opp = melee_modes::tu::setflow_view::opp_name(lad, o);
        self.conn = Some(conn::ConnData { view, strip, confirm: lad.confirm, secs, total: self.conn_total, frame: self.conn_frames });
        self.conn_frames = self.conn_frames.saturating_add(1);
    }

    /// The pieces only the select has (the error, the plate, the prompt): none.
    fn clear_select(&mut self) {
        self.err = None;
        self.plate = None;
        self.plate_frames = 0;
        self.prompt = melee_modes::tu::setflow_view::Prompt::None;
    }

    /// A set flow's connection error (Task 14, audit #13): `setflow_view::set_error` over the cells, on the select.
    fn err_step(&mut self, o: &Online, lad: &Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        let Some(view) = melee_modes::tu::setflow_view::set_error(self.flow, o) else {
            self.err = None;
            return;
        };
        if self.err.is_none() {
            eprintln!("setflow: connection error panel up ({} lines)", view.n);
        }
        let sh = project(p, opt);
        let me = melee_modes::tu::slippi_css::user().0;
        let mut strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        strip.opp = melee_modes::tu::setflow_view::opp_name(lad, o);
        self.err = Some(conn::ErrData { view, strip, confirm: lad.confirm });
    }

    /// The fallback's status plate (Task 14): the flows with a plate (`screens(flow).plate`), on the character select.
    fn plate_step(&mut self, scene: u8, o: &Online, lad: &Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        if scene as u32 != melee_types::GS_CSS || !screens(self.flow).plate {
            self.plate = None;
            self.plate_frames = 0;
            return;
        }
        let sh = project(p, opt);
        let me = melee_modes::tu::slippi_css::user().0;
        let mut strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        strip.opp = melee_modes::tu::setflow_view::opp_name(lad, o);
        let link = plate::Link { conn: o.conn, local_ready: o.local_ready, remote_ready: o.remote_ready };
        self.plate = Some(plate::PlateData { line: plate::plate_line(p, link), set_stage: plate::b8_set_stage(p), strip, frame: self.plate_frames, remote_ready: o.remote_ready });
        self.plate_frames = self.plate_frames.saturating_add(1);
    }

    /// The set flow's connection error this tick (tests).
    pub fn error(&self) -> Option<melee_modes::tu::setflow_view::ErrView> {
        self.err.filter(|_| self.on).map(|d| d.view)
    }

    /// The strike board this tick (tests).
    pub fn board_data(&self) -> Option<board::BoardData> {
        self.board.filter(|_| self.on)
    }

    /// The fallback's plate this tick (tests).
    pub fn plate(&self) -> Option<plate::PlateData> {
        self.plate.filter(|_| self.on)
    }

    /// The connection panel is up (a set waits for a dropped player, on the select).
    pub fn conn_up(&self) -> bool {
        self.on && self.conn.is_some()
    }

    /// The character select's pieces (Task 10): the guided and ladder flows on the online CSS.
    fn css_step(&mut self, scene: u8, o: &Online, lad: &Ladder, p: &Proc, opt: &melee_modes::tu::setflow_opt::Optimism) {
        if scene as u32 != melee_types::GS_CSS || !screens(self.flow).stamps {
            self.css = None;
            self.css_frames = 0;
            self.stamp_t = [u16::MAX; 2];
            return;
        }
        let sh = project(p, opt);
        let view = melee_modes::tu::setflow_view::css(self.flow, o, &sh, self.css_ask);
        // the stamp's drop: from the tick it turns LOCKED IN; the select's first sight of one drops nothing
        for k in 0..2 {
            let locked = matches!(view.stamps[k], melee_modes::tu::setflow_view::Stamp::Locked { .. });
            let end = motion::frames(motion::Motion::StampDrop);
            self.stamp_t[k] = match (locked, self.stamp_t[k]) {
                (false, _) => u16::MAX,
                (true, u16::MAX) if self.css_frames == 0 => end,
                (true, u16::MAX) => 0,
                (true, t) => t.saturating_add(1).min(end),
            };
        }
        let me = melee_modes::tu::slippi_css::user().0;
        let mut strip = melee_modes::tu::setflow_view::strip(lad, &sh, &me);
        strip.opp = melee_modes::tu::setflow_view::opp_name(lad, o);
        self.css = Some(css::CssData { view, strip, drop: self.stamp_t, frame: self.css_frames });
        self.css_frames = self.css_frames.saturating_add(1);
    }

    /// A set flow is on the online select: the layer draws.
    pub fn active(&self) -> bool {
        self.on
    }

    /// Draw into `b` (band space 640x480, layer MENU: under the settings overlay's MODAL). Nothing while inactive.
    pub fn draw(&mut self, b: &mut Batch, a: &mut Atlas) {
        if !self.on {
            self.last_quads = 0;
            return;
        }
        let q0 = b.len();
        let mut p = Pen::new(0xFFFE);
        p.layer = cmd::LAYER_MENU;
        // the piece the select scene draws itself (`scene.rs`) is left out here
        let inscene = self.inscene_piece;
        if let Some(d) = self.card {
            // the card covers every other piece (the score strip, the board, the select's stamps)
            if !matches!(inscene, Some(scene::Piece::Plate | scene::Piece::Over)) {
                cards::draw(b, &mut p, a, &mut self.art, &d);
            }
        } else if let Some(d) = self.board {
            if inscene != Some(scene::Piece::Board) {
                board::draw(b, &mut p, a, &mut self.art, &d);
            }
        } else if let Some(d) = self.css {
            if inscene != Some(scene::Piece::Css) {
                css::draw(b, &mut p, a, &d);
            }
        } else if let Some(d) = self.plate {
            plate::draw(b, &mut p, a, &d);
        } else if self.conn.is_none() && self.err.is_none() {
            self.placeholder(b, &p, a);
        }
        // the connection panel over the base (`setflow_view::top`: Conn over the base layer); a set's connection error
        // in its look (it carries its own hold row); else the one Z prompt at the select's foot (not on the board or a
        // card, which carry their own footers)
        if let Some(d) = self.err {
            conn::draw_error(b, &mut p, a, &d);
        } else if let Some(d) = self.conn {
            conn::draw(b, &mut p, a, &d);
        } else if self.card.is_none() && self.board.is_none() {
            plate::prompt_footer(b, &p, a, self.prompt);
        }
        self.last_quads = b.len() - q0;
    }

    /// The skeleton's placeholder (the screens no task draws yet).
    fn placeholder(&self, b: &mut Batch, p: &Pen, a: &Atlas) {
        // the 4:3 band's outline (the screens are laid out on it; wide windows reach past it)
        let [x, y, w, h] = look::BAND;
        let t = 2.0;
        b.rect(p, a, x, y, w, t, look::ME, 0.0);
        b.rect(p, a, x, y + h - t, w, t, look::ME, 0.0);
        b.rect(p, a, x, y, t, h, look::ME, 0.0);
        b.rect(p, a, x + w - t, y, t, h, look::ME, 0.0);
        // the score strip's placeholder: its plate, the meta plate over it, the two name plates
        b.rect(p, a, 160.0, 10.0, 320.0, 44.0, look::RAISED & 0xFFFF_FF00 | 0xE0, 0.0);
        b.rect(p, a, 250.0, 4.0, 140.0, 12.0, look::STEEL, look::SHEAR);
        b.rect(p, a, 170.0, 24.0, 100.0, 22.0, look::ME, look::SHEAR);
        b.rect(p, a, 370.0, 24.0, 100.0, 22.0, look::THEM, look::SHEAR);
    }

    /// The demo's shot is due this tick: (path, width, height). Once.
    pub fn shot_due(&mut self) -> Option<(String, u32, u32)> {
        let s = self.shot.as_mut().filter(|s| !s.done && self.demo_frame >= SHOT_AT)?;
        s.done = true;
        Some((s.path.clone(), s.w, s.h))
    }
}

/// `1280x720`.
fn shot_size(v: &str) -> Option<(u32, u32)> {
    let (w, h) = v.trim().split_once('x')?;
    Some((w.parse().ok().filter(|&w| w > 0 && w <= 7680)?, h.parse().ok().filter(|&h| h > 0 && h <= 4320)?))
}

/// The batch and atlas the native layers draw into when no UI mod host exists, built once at boot outside the arena:
/// the set-flow layer and the settings overlay share it (one frame, one draw call), and nobody builds an atlas lazily
/// (opening Settings in a fight costs no face build, agy #5).
pub struct Shared {
    pub batch: Batch,
    pub atlas: Atlas,
    /// The disc's font is on the atlas.
    sis: bool,
    /// The last frame had quads (a frame after it is handed once even when empty, to clear the screen).
    shown: bool,
    /// The renderer is to get the batch's frame: set by a tick that built one, cleared only by the present that hands
    /// it ([`Shared::take_hand`]). A tick that builds nothing leaves it as it is, so the empty frame that clears the
    /// last card is never dropped by a second tick before a present (Dec 9 live test: two ticks between presents at
    /// the match start lost it, and the intro card stayed over the whole game: the renderer keeps its last UI frame).
    hand: bool,
}

impl Shared {
    pub fn new() -> Shared {
        Shared { batch: Batch::with_capacity(2048), atlas: Atlas::new(), sis: false, shown: false, hand: false }
    }

    /// This tick's frame of the native layers: the set-flow layer, then the settings overlay. Returns whether the
    /// renderer is to get it (it has quads, or it clears the last one); nothing is built while nothing shows.
    pub fn build(&mut self, sf: &mut SetFlowLayer, o: Option<&mut crate::settings_overlay::Overlay>) -> bool {
        let ov = o.as_ref().is_some_and(|o| o.wants_draw());
        melee_gx::ui_font::install_sis(&mut self.atlas, &mut self.sis, ov); // the set flow has no text in it
        if !sf.active() && !ov && !self.shown {
            sf.last_quads = 0;
            if let Some(o) = o {
                o.last_quads = 0;
                o.shown = false;
            }
            // (a frame built by an earlier tick and not presented yet stays due: `hand` is the present's to clear)
            return false;
        }
        self.batch.begin();
        sf.draw(&mut self.batch, &mut self.atlas);
        if let Some(o) = o {
            o.draw(&mut self.batch, &mut self.atlas);
            o.shown = o.wants_draw();
        }
        self.batch.finish(false);
        self.shown = !self.batch.frame.quads.is_empty();
        self.hand = true;
        true
    }

    pub fn ui_frame(&mut self) -> (&UiFrame, &mut Atlas) {
        (&self.batch.frame, &mut self.atlas)
    }

    /// The present: the frame to hand to the renderer, if a tick built one since the last present (then it is not due
    /// again until a tick builds another).
    pub fn take_hand(&mut self) -> Option<(&UiFrame, &mut Atlas)> {
        if !std::mem::take(&mut self.hand) {
            return None;
        }
        Some((&self.batch.frame, &mut self.atlas))
    }

    /// A frame is due to the renderer (tests).
    pub fn due(&self) -> bool {
        self.hand
    }

    /// The last built frame had quads: the window shows native UI (the screenshot takes the window then).
    pub fn showing(&self) -> bool {
        self.shown
    }
}

/// The one line saying where the set-flow screens' pictures came from (the boot, after building them): the disc's
/// CSS and stage-select files, or none (the cards draw the flat DISC ART frame).
pub fn art_source_line() -> String {
    let fighters = (0..=0x40).filter(|&ck| melee_modhost::ui::fighter_art::get(ck, 1).is_some()).count();
    let stages = ONLINE_STAGES.iter().filter(|&&id| melee_modhost::ui::stage_art::get(id, 0).is_some()).count();
    art_line(fighters, stages, ONLINE_STAGES.len())
}

/// [`art_source_line`] over its counts (pure, tested).
pub fn art_line(fighters: usize, stages: usize, of: usize) -> String {
    let f = if fighters > 0 { format!("{fighters} fighter portraits from the disc (MnSlChr)") } else { "no fighter portraits (the disc's MnSlChr had none: DISC ART frames)".into() };
    let st = if stages > 0 { format!("{stages}/{of} stage pictures from the disc (MnSlMap)") } else { "no stage pictures (the disc's MnSlMap had none: DISC ART frames)".into() };
    format!("setflow: art: {f}; {st}")
}

/// CPU raster of a UI frame (shots, headless checks): a `w` x `h` window over a dark ground, the 4:3 band centred in it
/// (`melee_gx::ui::band_in`), band quads scaled onto it, window quads in pixels.
pub fn raster(frame: &UiFrame, a: &Atlas, w: u32, h: u32) -> Vec<u8> {
    let band = melee_gx::ui::band_in([0.0, 0.0, w as f32, h as f32]);
    let bs = band[2] / 640.0;
    let mut px = vec![0u8; (w * h * 4) as usize];
    for c in px.chunks_mut(4) {
        c.copy_from_slice(&[40, 52, 70, 255]);
    }
    let at = melee_gx::ui::ATLAS as f32;
    for q in &frame.quads {
        // to window pixels: (ox, oy) + band units * s
        let (ox, oy, s) = if q.flags & melee_gx::ui::Q_WINDOW != 0 { (0.0, 0.0, 1.0) } else { (band[0], band[1], bs) };
        let [qx, qy, qw, qh] = q.rect;
        if qw <= 0.0 || qh <= 0.0 {
            continue;
        }
        // the quad's corners as the shader places them (shear: the top side shear * h right of the bottom; then the
        // rotation about `piv`), for the pixel bounds
        let (cs, sn) = (q.rot.cos(), q.rot.sin());
        let place = |x: f32, y: f32| {
            if q.rot == 0.0 {
                return (x, y);
            }
            let (dx, dy) = (x - q.piv[0], y - q.piv[1]);
            (q.piv[0] + dx * cs - dy * sn, q.piv[1] + dx * sn + dy * cs)
        };
        let corners = [place(qx + q.shear * qh, qy), place(qx + qw + q.shear * qh, qy), place(qx, qy + qh), place(qx + qw, qy + qh)];
        let (mut bx0, mut by0, mut bx1, mut by1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (cx, cy) in corners {
            bx0 = bx0.min(cx);
            by0 = by0.min(cy);
            bx1 = bx1.max(cx);
            by1 = by1.max(cy);
        }
        // the clip (pen units, as the quad): [x0, y0, x1, y1]
        let [c0, c1, c2, c3] = q.clip;
        let (bx0, by0, bx1, by1) = (bx0.max(c0), by0.max(c1), bx1.min(c2), by1.min(c3));
        if bx1 <= bx0 || by1 <= by0 {
            continue;
        }
        let (x0, y0) = ((ox + bx0 * s).max(0.0) as i32, (oy + by0 * s).max(0.0) as i32);
        let (x1, y1) = ((ox + bx1 * s).ceil().min(w as f32) as i32, (oy + by1 * s).ceil().min(h as f32) as i32);
        let c = q.rgba.to_be_bytes();
        for yy in y0..y1 {
            for xx in x0..x1 {
                // the pixel centre in the quad's own units: rotation undone about `piv`, then the shear
                let (px_, py_) = ((xx as f32 + 0.5 - ox) / s, (yy as f32 + 0.5 - oy) / s);
                let (mut lx, mut ly) = (px_, py_);
                if q.rot != 0.0 {
                    let (dx, dy) = (px_ - q.piv[0], py_ - q.piv[1]);
                    lx = q.piv[0] + dx * cs + dy * sn;
                    ly = q.piv[1] - dx * sn + dy * cs;
                }
                if q.shear != 0.0 {
                    lx -= q.shear * (qy + qh - ly);
                }
                // a sheared or rotated quad's bounds hold pixels outside it (the shapes' own fields cut theirs)
                let kind0 = (q.flags & melee_gx::ui::Q_SHAPE_MASK) >> melee_gx::ui::Q_SHAPE_SHIFT;
                if kind0 == 0 && (lx < qx || lx >= qx + qw || ly < qy || ly >= qy + qh) {
                    continue;
                }
                let u = q.uv[0] + (q.uv[2] - q.uv[0]) * (lx - qx) / qw;
                let v = q.uv[1] + (q.uv[3] - q.uv[1]) * (ly - qy) / qh;
                // premultiplied source colour and coverage: an analytic shape, or the atlas texel (premultiplied page)
                let kind = (q.flags & melee_gx::ui::Q_SHAPE_MASK) >> melee_gx::ui::Q_SHAPE_SHIFT;
                let (src, al) = if kind != 0 {
                    let (sx, sy) = (lx - qx - qw * 0.5, ly - qy - qh * 0.5);
                    let g = if kind == melee_gx::ui::SHAPE_GLOW { q.shape[2] } else { 0.0 };
                    let d = melee_gx::ui::sd_round_box(sx, sy, qw * 0.5 - g, qh * 0.5 - g, q.shape[0]) * s;
                    let co = (0.5 - d).clamp(0.0, 1.0);
                    let ci = if q.shape[1] > 0.0 { (0.5 - d - q.shape[1] * s).clamp(0.0, 1.0) } else { co };
                    let c2 = q.rgba2.to_be_bytes();
                    let (fa, la) = (c[3] as f32 / 255.0 * ci, c2[3] as f32 / 255.0 * (co - ci));
                    ([0, 1, 2].map(|k| c[k] as f32 * fa + c2[k] as f32 * la), fa + la)
                } else {
                    let (tu, tv) = (((u * at) as usize).min(at as usize - 1), ((v * at) as usize).min(a.rows().saturating_sub(1)));
                    let tx = &a.px[(tv * at as usize + tu) * 4..][..4];
                    let ca = c[3] as f32 / 255.0;
                    ([0, 1, 2].map(|k| c[k] as f32 * tx[k] as f32 / 255.0 * ca), ca * tx[3] as f32 / 255.0)
                };
                let o = ((yy as u32 * w + xx as u32) * 4) as usize;
                for k in 0..3 {
                    px[o + k] = (src[k] + px[o + k] as f32 * (1.0 - al)) as u8;
                }
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_modes::tu::slippi_online::MODE_RANKED;
    use melee_types::{GS_CSS, GS_MENU, GS_SSS, GS_VS};

    /// Dec 9 live test: the cards drew DISC ART frames though the disc's 25 portraits had loaded: the cells had lost the
    /// fighters by the time the card showed (game 1, the match start) or did not have the opponent's yet (game 2's
    /// rematch select). The layer keeps the set's last known fighters; a fallback names the fighter in the log.
    #[test]
    fn fighters_are_kept_through_the_set() {
        assert_eq!(latch_chars([None, None], [Some(20), Some(9)]), [Some(20), Some(9)]);
        assert_eq!(latch_chars([Some(20), Some(9)], [None, None]), [Some(20), Some(9)], "cleared cells keep the fighters");
        assert_eq!(latch_chars([Some(20), Some(9)], [Some(20), None]), [Some(20), Some(9)], "the rematch select before their lock-in");
        assert_eq!(latch_chars([Some(20), Some(9)], [Some(2), Some(20)]), [Some(2), Some(20)], "a new pick replaces");
        let mut l = SetFlowLayer::with_demo(None);
        let (o, _, p) = guided();
        l.chars = [Some(20), Some(20)];
        l.step(GS_CSS as u8, true, &o, &Ladder::default(), &p);
        assert_eq!(l.chars, [None, None], "no set on the select: the next set starts unknown");
        // another set's fighters never show, even with no select frame off the flow between (agy rv54)
        let (o2, lad, p) = guided();
        let opt = Default::default();
        l.card_step(&o2, &lad, &p, &opt);
        let first = l.chars;
        assert!(first[0].is_some(), "the set's fighters are kept");
        let mut gone = lad;
        gone.code = Default::default();
        gone.name = Default::default();
        l.card_step(&Online::default(), &gone, &Proc::default(), &opt);
        assert_eq!(l.chars, first, "the set closed while the results were up (names cleared): the set-over card keeps them");
        let mut lad2 = lad;
        lad2.code = "NEW#1".into();
        l.card_step(&Online::default(), &lad2, &Proc::default(), &opt);
        assert_eq!(l.chars, [None, None], "a new opponent: the old fighters are dropped");
        // after a set-over card, leaving the select ends them (a rematch with the same opponent starts unknown)
        l.chars = [Some(2), Some(9)];
        l.over_seen = true;
        l.step(GS_MENU as u8, false, &Online::default(), &lad2, &Proc::default());
        assert_eq!((l.chars, l.over_seen), ([None, None], false));
        assert_eq!(fallback_line(1, None, -1), "setflow: art: the opponent's fighter is not known yet: DISC ART frame");
        assert_eq!(fallback_line(0, Some(20), 20), "setflow: art: my fighter 20 (kind 20) has no portrait from the disc: DISC ART frame");
        assert!(fallback_line(1, Some(200), -1).contains("fighter 200 has no port kind"));
    }

    /// Demo 01's state (a guided set's strike board) as the cells would hold it.
    fn guided() -> (Online, Ladder, Proc) {
        let (lad, p, on, _) = demo::state(1, 5);
        let mut o = Online::default();
        on(&mut o);
        (o, lad, p)
    }

    fn quads(sf: &mut SetFlowLayer) -> usize {
        let mut b = Batch::with_capacity(256);
        let mut a = Atlas::new();
        b.begin();
        sf.draw(&mut b, &mut a);
        b.finish(false);
        b.frame.quads.len()
    }

    #[test]
    fn inactive_outside_online_select() {
        let (o, lad, p) = guided();
        // a fight and the main menu: nothing, whatever the cells say
        for scene in [GS_VS as u8, GS_MENU as u8] {
            let mut sf = SetFlowLayer::with_demo(None);
            sf.step(scene, true, &o, &lad, &p);
            assert!(!sf.active(), "scene {scene}");
            assert_eq!(quads(&mut sf), 0, "scene {scene}");
        }
        // not the online select (the offline CSS)
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, false, &o, &lad, &p);
        assert!(!sf.active());
        // the queue select (Ranked's): the existing text panel
        let mut q = o.clone();
        q.mode = MODE_RANKED;
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &q, &lad, &p);
        assert!(!sf.active());
        assert_eq!(quads(&mut sf), 0);
        // the control: the online CSS and SSS of a guided set draw
        for scene in [GS_CSS as u8, GS_SSS as u8] {
            let mut sf = SetFlowLayer::with_demo(None);
            sf.step(scene, true, &o, &lad, &p);
            assert!(sf.active(), "scene {scene}");
            assert!(quads(&mut sf) > 0, "scene {scene}");
        }
    }

    /// The SSS has its own flag: the CSS's is cleared as the CSS leaves for the stage select (review: the strike board
    /// never drew on the real online SSS).
    #[test]
    fn select_flag_follows_the_scene() {
        let (css, sss, vs) = (GS_CSS as u8, GS_SSS as u8, GS_VS as u8);
        assert!(select_flag(css, true, false));
        assert!(!select_flag(css, false, true));
        assert!(select_flag(sss, false, true), "the strike board: the CSS's flag is off there");
        assert!(!select_flag(sss, true, false));
        assert!(!select_flag(vs, true, true));
        assert!(in_select(sss, select_flag(sss, false, true)));
    }

    #[test]
    fn layers_share_one_batch() {
        let (o, lad, p) = guided();
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &o, &lad, &p);
        let mut sh = Shared::new();
        // ours alone
        assert!(sh.build(&mut sf, None));
        let alone: Vec<_> = sh.batch.frame.quads.iter().map(|q| q.rect).collect();
        assert!(!alone.is_empty());
        // with the settings overlay open: one frame, ours first, the overlay's after
        let mut ov = crate::settings_overlay::Overlay::new(40);
        ov.save = false;
        ov.open = true;
        assert!(sh.build(&mut sf, Some(&mut ov)));
        let both: Vec<_> = sh.batch.frame.quads.iter().map(|q| q.rect).collect();
        assert!(ov.last_quads > 50);
        assert_eq!(both.len(), alone.len() + ov.last_quads);
        assert_eq!(&both[..alone.len()], &alone[..], "the set-flow quads come first");
    }

    /// The first text is drawn in the disc's font, even if the worker that makes it has only begun.
    #[test]
    fn the_discs_font_is_there_for_the_first_list() {
        use melee_gx::ui_font::{set_sis_source, SisSource, FACE_SANS, FACE_SIS};
        set_sis_source(SisSource { tiles: vec![0xFF; 0x200], chars: vec![('A', 0, 2, 2)] });
        let mut sh = Shared::new();
        let mut ov = crate::settings_overlay::Overlay::new(40);
        (ov.save, ov.open) = (false, true);
        assert!(sh.build(&mut SetFlowLayer::with_demo(None), Some(&mut ov)));
        let width = |face: usize| sh.atlas.faces[face].glyphs[melee_gx::ui::glyph_index('A')].adv;
        assert_ne!(width(FACE_SIS), width(FACE_SANS));
    }

    #[test]
    fn no_lazy_atlas() {
        let mut sh = Shared::new();
        let n0 = melee_gx::ui::atlas_builds();
        let mut sf = SetFlowLayer::with_demo(None);
        let mut ov = crate::settings_overlay::Overlay::new(40);
        ov.save = false;
        ov.open = true;
        for _ in 0..3 {
            assert!(sh.build(&mut sf, Some(&mut ov)));
        }
        ov.open = false;
        sh.build(&mut sf, Some(&mut ov));
        assert_eq!(melee_gx::ui::atlas_builds(), n0, "opening Settings builds no atlas after boot");
    }

    #[test]
    fn art_line_says_where_from() {
        let l = art_line(26, 6, 6);
        assert!(l.contains("26 fighter portraits from the disc") && l.contains("6/6 stage pictures from the disc"), "{l}");
        let l = art_line(0, 0, 6);
        assert!(l.contains("no fighter portraits") && l.contains("no stage pictures"), "{l}");
    }

    #[test]
    fn demo_parses_its_numbers() {
        assert_eq!(demo::parse("01"), Some(1));
        assert_eq!(demo::parse("8"), Some(8));
        assert_eq!(demo::parse("09"), Some(9));
        assert_eq!(demo::parse("x"), None);
        assert_eq!(demo::parse("10"), Some(10));
        // every fixture is a set flow the layer draws (07 after its set's first ticks)
        assert_eq!(demo::parse("11"), Some(11));
        assert_eq!(demo::parse("14"), Some(14));
        assert_eq!(demo::parse("15"), Some(15));
        assert_eq!(demo::parse("16"), Some(16));
        assert_eq!(demo::parse("17"), Some(17));
        assert_eq!(demo::parse("18"), Some(18));
        assert_eq!(demo::parse("19"), Some(19));
        assert_eq!(demo::parse("21"), Some(21));
        assert_eq!(demo::parse("22"), None);
        assert_eq!(demo::parse("0"), None);
        for n in 1..=21 {
            let mut sf = SetFlowLayer::with_demo(None);
            for f in 0..5 {
                let (lad, p, on, _) = demo::state(n, f);
                let mut o = Online::default();
                on(&mut o);
                sf.step(GS_CSS as u8, true, &o, &lad, &p);
            }
            assert!(sf.active(), "demo {n}");
        }
    }

    /// A ladder set's stage rule (ladder_pick.rs): its pick on the stage select is the strike board, in the ladder
    /// flow, with the picker's last win struck out; the opponent's pick is the same board, mine false; a ladder set
    /// without the rule (no guided cell) never shows a board.
    #[test]
    fn ladder_pick_board() {
        use melee_modes::tu::slippi_proc::{TL_WON, PS_PICK};
        for n in 19..=21 {
            let mut sf = SetFlowLayer::with_demo(None);
            let (lad, p, on, _) = demo::state(n, 0);
            let mut o = Online::default();
            on(&mut o);
            sf.step(GS_SSS as u8, true, &o, &lad, &p);
            assert_eq!(sf.flow, Flow::Ladder, "demo {n}");
            let d = sf.board_data().unwrap_or_else(|| panic!("demo {n}: the board"));
            assert!(d.strike_won && d.step == PS_PICK);
            assert_eq!(d.view.mine, n != 20);
            let won: Vec<u16> = d.view.tiles[..d.view.n].iter().filter(|t| t.look == TL_WON).map(|t| t.id).collect();
            assert_eq!(won, vec![if n == 20 { demo::PS } else { demo::FD }], "demo {n}: the last win struck out");
            assert_eq!(d.view.secs, if n == 20 { 17 } else { 24 });
            assert_eq!(d.note.is_some(), n == 21, "demo {n}: the refusal's note");
            // no rule: the ladder flow's select, no board
            let mut sf = SetFlowLayer::with_demo(None);
            sf.step(GS_SSS as u8, true, &o, &lad, &Proc::default());
            assert!(sf.board_data().is_none());
        }
    }

    /// Task 12: the menu-scene frame of the in-window match start, uncovered between the lock-in and the VS scene, is a
    /// violation; covered, none. (Invented ticks.)
    #[test]
    fn cover_audit_flags_an_uncovered_menu_frame() {
        let log = |c: u8| {
            format!(
                "setflow: present tick 3600 scene 8 screen Css cover 0\n\
                 online css: session: the opponent locked in fighter 2 colour 0\n\
                 setflow: present tick 3601 scene 8 screen Css cover 0\n\
                 online css: procedure: ready: locked in by itself, fighter 20 colour 0 stage 31\n\
                 setflow: present tick 3691 scene 8 screen Card cover 1\n\
                 play: tick 3692: scene menu (mode 1, scene kind 1, state 0)\n\
                 setflow: present tick 3692 scene 1 screen Card cover {c}\n\
                 play: tick 3696: scene vs (mode 2, scene kind 2, state 2)\n\
                 setflow: present tick 3696 scene 2 screen Fight cover 0\n"
            )
        };
        let v = cover_audit(&log(0));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("3692"), "{v:?}");
        assert!(cover_audit(&log(1)).is_empty(), "the opponent's lock-in is not this client's");
        // this client's lock-in on the select: the CSS and SSS frames after it are covered too
        for (lock, scene) in [("online css: locked in fighter 2 colour 0 stage unset", 8), ("ladder: procedure: set 4 rev 17: locked in (game 2)", 9)] {
            let l = format!("{lock}\nsetflow: present tick 5 scene {scene} screen Card cover 0\n");
            assert_eq!(cover_audit(&l).len(), 1, "{lock}");
        }
        assert!(cover_audit("slippi: the opponent locked in for the next game before this match was over; held for the select\nsetflow: present tick 5 scene 8 screen Css cover 0\n").is_empty());
        // the first VS present ends the lock-in's window
        assert!(cover_audit("online css: locked in fighter 2 colour 0 stage unset\nsetflow: present tick 5 scene 2 screen Fight cover 0\nsetflow: present tick 9 scene 8 screen Css cover 0\n").is_empty());
        // game 1: the select's scene seen again after the board, whatever screen the sequence names
        let back = "setflow: present tick 10 scene 9 screen Board cover 0\nsetflow: present tick 11 scene 8 screen Card cover 0\n";
        assert_eq!(cover_audit(back).len(), 1);
        let covered = "setflow: present tick 10 scene 9 screen Board cover 0\nsetflow: present tick 11 scene 8 screen Card cover 1\n";
        assert!(cover_audit(covered).is_empty());
        let fight = "play: tick 3696: scene vs (mode 2, scene kind 2, state 2)\nsetflow: present tick 3697 scene 2 screen Card cover 1\n";
        assert_eq!(cover_audit(fight).len(), 1);
        // game 2: the select after the board is the sequence's (Board 2, Css 3)
        let g2 = "play: tick 1: scene vs (mode 2, scene kind 2, state 2)\nsetflow: present tick 10 scene 9 screen Board cover 0\nsetflow: present tick 11 scene 8 screen Css cover 0\n";
        assert!(cover_audit(g2).is_empty());
    }

    /// Task 12: the layer stays on from `to_match` through the menu and loading scenes, covering, and is off from the
    /// first presented VS frame.
    #[test]
    fn active_through_the_transition() {
        let (o, lad, mut p) = guided();
        p.phase = melee_modes::tu::slippi_proc::PH_READY;
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &o, &lad, &p);
        assert!(sf.active() && sf.covering(), "the lock-in under the Launch card");
        sf.local.to_match = true;
        sf.step(GS_MENU as u8, false, &o, &lad, &p);
        assert!(sf.active() && sf.covering(), "the menu scene of the match start");
        assert!(quads(&mut sf) > 0);
        sf.presented(GS_MENU as u8, 3692);
        assert!(sf.active());
        sf.presented(GS_VS as u8, 3696);
        assert!(!sf.active() && !sf.covering(), "the first VS present ends it");
        assert!(!sf.local.to_match);
        sf.step(GS_VS as u8, false, &o, &lad, &p);
        assert!(!sf.active());
        assert_eq!(quads(&mut sf), 0, "no fight frame touched");
        // to_match with no set (plain Direct): nothing
        let mut q = o.clone();
        q.mode = MODE_RANKED;
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &q, &lad, &p);
        sf.local.to_match = true;
        sf.step(GS_MENU as u8, false, &q, &lad, &p);
        assert!(!sf.active());
    }

    /// Dec 9 live test: the intro card stayed over the whole online game. The real order of a run without UI mods
    /// (`RetailPlay`): each tick the layer ticks and the shared batch is built; each present hands the batch if a tick
    /// built one, then tells the layer the frame's scene. Here the select locks in under the card, the in-window match
    /// start (`transition_begin("select->match")`: the cover over the menu scene), then the VS scene, with two ticks
    /// between presents at each step (a match start's burst). What the renderer last got must be empty from the first
    /// VS present on: it keeps its last UI frame until handed another.
    #[test]
    fn the_card_goes_when_the_match_starts() {
        let (mut o, lad, mut p) = guided();
        p.phase = melee_modes::tu::slippi_proc::PH_READY;
        o.lock = Some((20, 0));
        let mut sf = SetFlowLayer::with_demo(None);
        let mut sh = Shared::new();
        // the renderer: the quads of the last UI frame it was handed
        let mut screen = 0usize;
        let mut present = |sh: &mut Shared, sf: &mut SetFlowLayer, scene: u8, tick: u64, screen: &mut usize| {
            if let Some((f, _)) = sh.take_hand() {
                *screen = f.quads.len();
            }
            sf.presented(scene, tick);
        };
        let mut t = 0u64;
        let mut tick = |sf: &mut SetFlowLayer, sh: &mut Shared, scene: u8, online: bool, to_match: bool| {
            // `SetFlowLayer::tick`: the transition flag from `note_to_match` until the VS scene
            sf.local.to_match = to_match && scene as u32 != GS_VS;
            if scene as u32 == GS_VS || !in_select(scene, online) && !(sf.local.to_match && sf.flow != Flow::Off) {
                sf.on = false;
            } else {
                sf.step(scene, online, &o, &lad, &p);
            }
            sh.build(sf, None);
        };
        // the select, locked in under the card
        for _ in 0..3 {
            tick(&mut sf, &mut sh, GS_CSS as u8, true, false);
        }
        t += 1;
        present(&mut sh, &mut sf, GS_CSS as u8, t, &mut screen);
        assert!(sf.covering() && screen > 0, "the Launch card is up");
        // the match start: the menu scene's blip, covered
        for _ in 0..2 {
            tick(&mut sf, &mut sh, GS_MENU as u8, false, true);
        }
        t += 1;
        present(&mut sh, &mut sf, GS_MENU as u8, t, &mut screen);
        assert!(sf.covering() && screen > 0, "the menu blip under the card");
        // the VS scene: two ticks, then the present (the burst that lost the clearing frame)
        for _ in 0..2 {
            tick(&mut sf, &mut sh, GS_VS as u8, false, true);
        }
        t += 1;
        present(&mut sh, &mut sf, GS_VS as u8, t, &mut screen);
        assert!(!sf.active() && !sf.covering());
        assert_eq!(screen, 0, "the renderer was handed the empty frame: the card is gone from the match");
        // and it stays gone through the game, burst or not, with nothing rebuilt
        for k in 0..10 {
            for _ in 0..(1 + k % 3) {
                tick(&mut sf, &mut sh, GS_VS as u8, false, false);
            }
            t += 1;
            present(&mut sh, &mut sf, GS_VS as u8, t, &mut screen);
            assert_eq!(screen, 0);
        }
        assert!(!sh.due(), "nothing more to hand while nothing shows");
    }

    /// Dec 9 live test: a ladder set has no procedure, so the cards' portraits came from neither side's fighter.
    #[test]
    fn cards_know_the_fighters_and_the_stage() {
        let p = Proc::default();
        let o = Online { lock: Some((20, 1)), theirs_char: Some(2), lock_stage: Some(2), ..Default::default() };
        assert_eq!(card_chars(&p, &o), [Some(20), Some(2)]);
        let q = Proc { my_char: Some(9), opp_char: Some(1), ..p };
        assert_eq!(card_chars(&q, &o), [Some(9), Some(1)], "the procedure's first");
        assert_eq!(card_chars(&p, &Online::default()), [None, None]);
        let c = Card::Intro { kind: CardKind::Launch, game_no: 1, score: [0, 0], games: [None; 5] };
        assert_eq!(with_stage_now(c, &o), Card::Intro { kind: CardKind::Launch, game_no: 1, score: [0, 0], games: [Some(2), None, None, None, None] });
        let played = Card::Intro { kind: CardKind::Score, game_no: 2, score: [1, 0], games: [Some(31), None, None, None, None] };
        assert_eq!(with_stage_now(played, &Online { theirs_stage: Some(8), ..Default::default() }), Card::Intro { kind: CardKind::Score, game_no: 2, score: [1, 0], games: [Some(31), Some(8), None, None, None] });
        assert_eq!(with_stage_now(c, &Online::default()), c, "no stage known: the row as it was");
        // both lock-ins carry a stage: the lower port's wins (Slippi's online_scene)
        let both = |local_index| Online { local_index, lock_stage: Some(2), theirs_stage: Some(31), ..Default::default() };
        let g1 = |o: &Online| match with_stage_now(c, o) {
            Card::Intro { games, .. } => games[0],
            _ => None,
        };
        assert_eq!(g1(&both(0)), Some(2), "I am the lower port");
        assert_eq!(g1(&both(1)), Some(31), "the opponent is");
    }

    /// Task 12: game 2's select sits under the Counting card, then the Score card for `INTRO_FRAMES`, then the board;
    /// the board's exit is held until then. `score_frames` starts at 0 for the new game.
    #[test]
    fn game2_waits_under_the_card() {
        use melee_modes::tu::setflow_view::SetScreen;
        use melee_modes::tu::slippi_proc::{PH_READY, PS_BAN, PS_NONE};
        let (o, lad, p0) = guided();
        let mut sf = SetFlowLayer::with_demo(None);
        // game 1 locked in, then played: the site's stale ready
        let ready = Proc { phase: PH_READY, step: PS_NONE, game_no: 1, my_char: Some(2), ..p0 };
        sf.step(GS_CSS as u8, true, &o, &lad, &ready);
        assert_eq!(sf.screen(), (SetScreen::Card, Some(CardKind::Launch)));
        sf.local.game_over_here = true;
        sf.step(GS_CSS as u8, true, &o, &lad, &ready);
        assert_eq!(sf.screen(), (SetScreen::Card, Some(CardKind::Counting)));
        assert!(sf.covering());
        // counted: game 2's ban, the score shows first, the board's exit held
        sf.local.game_over_here = false;
        let ban = Proc { phase: PH_PROCEDURE, step: PS_BAN, game_no: 2, score: [1, 0], my_char: None, ..p0 };
        sf.step(GS_CSS as u8, true, &o, &lad, &ban);
        assert_eq!(sf.screen(), (SetScreen::Card, Some(CardKind::Score)));
        assert_eq!(sf.held(), 2);
        for _ in 0..INTRO_FRAMES {
            sf.step(GS_CSS as u8, true, &o, &lad, &ban);
        }
        assert_eq!(sf.screen().0, SetScreen::Board);
        assert_eq!(sf.held(), 0, "the exit goes");
        assert!(sf.covering(), "still the select's scene: covered until the stage select shows");
        sf.step(GS_SSS as u8, true, &o, &lad, &ban);
        assert!(!sf.covering(), "the board");
    }

    /// Fix round 1: game 2 counted while the set waits for a dropped player (PH_REJOIN): the score card runs out under
    /// the wait, then the ban step shows the board and the hold is released (a wait no longer holds it for good).
    #[test]
    fn a_drop_between_games_releases_the_board() {
        use melee_modes::tu::setflow_view::SetScreen;
        use melee_modes::tu::slippi_proc::{PH_REJOIN, PS_BAN};
        let (o, lad, p0) = guided();
        let mut sf = SetFlowLayer::with_demo(None);
        let rejoin = Proc { phase: PH_REJOIN, step: PS_BAN, game_no: 2, score: [1, 0], my_char: None, ..p0 };
        for _ in 0..INTRO_FRAMES + 30 {
            sf.step(GS_CSS as u8, true, &o, &lad, &rejoin);
        }
        assert_eq!(sf.screen(), (SetScreen::Card, Some(CardKind::Waiting)), "the drop's wait, after the score");
        assert_eq!(sf.held(), 0, "the score has shown: the hold is off even under the wait");
        let ban = Proc { phase: PH_PROCEDURE, ..rejoin };
        sf.step(GS_CSS as u8, true, &o, &lad, &ban);
        assert_eq!(sf.screen().0, SetScreen::Board, "the wait raised nothing: the board");
        assert_eq!(sf.held(), 0);
    }

    /// Fix round 1: a game won here holds the next game's board exit at once (the select's inputs run before the
    /// layer's first tick there).
    #[test]
    fn a_won_game_holds_the_next_board_at_once() {
        let (o, lad, mut p) = guided();
        p.phase = melee_modes::tu::slippi_proc::PH_READY;
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &o, &lad, &p);
        assert_eq!(sf.held(), 0, "game 1: no hold");
        sf.replay_seen((0, 0), (1, 0), true);
        assert_eq!(sf.held(), 2, "game 1 won: game 2's exit held");
        // a game with no winner is played again: no hold for a next game
        let mut sf = SetFlowLayer::with_demo(None);
        sf.step(GS_CSS as u8, true, &o, &lad, &p);
        sf.replay_seen((0, 0), (1, 0), false);
        assert_eq!(sf.held(), 0);
    }

    /// Task 12: a game played again under the same number (a desync or a drop with no winner; an excluded game) opens
    /// the sequence again: the select is not covered as Waiting forever.
    #[test]
    fn a_replayed_game_resets_the_sequence() {
        use melee_modes::tu::setflow_view::SetScreen;
        assert!(replayed((1, 0), (2, 0), false), "a game ended with no winner");
        assert!(!replayed((1, 0), (2, 0), true), "a won game: the next game");
        assert!(replayed((2, 0), (2, 1), true), "the site excluded the game");
        assert!(!replayed((2, 1), (2, 1), false), "nothing new");
        let (o, lad, p0) = guided();
        let mut sf = SetFlowLayer::with_demo(None);
        let ready = Proc { phase: melee_modes::tu::slippi_proc::PH_READY, step: melee_modes::tu::slippi_proc::PS_NONE, game_no: 1, my_char: Some(2), ..p0 };
        sf.step(GS_CSS as u8, true, &o, &lad, &ready);
        assert_eq!(sf.screen().1, Some(CardKind::Launch));
        // game 1 again: the site's character step, nothing declared
        let again = Proc { phase: PH_PROCEDURE, step: melee_modes::tu::slippi_proc::PS_CHAR, game_no: 1, my_char: None, mine: true, ..p0 };
        sf.step(GS_CSS as u8, true, &o, &lad, &again);
        assert_eq!(sf.screen(), (SetScreen::Card, Some(CardKind::Waiting)), "one way: covered");
        sf.replay_seen((1, 0), (2, 0), false);
        sf.step(GS_CSS as u8, true, &o, &lad, &again);
        assert_eq!(sf.screen(), (SetScreen::Css, None), "the replayed game's select");
    }

    /// Set 13 (Dec 12): a ladder set's select after a re-dial between games (a new Direct session: its own count back
    /// to 0) is game 2 by the site's score, never "GAME 1" under the Waiting card for the rest of the game; with no
    /// score from the site either, the count that went back starts the sequence over (logged) rather than covering.
    #[test]
    fn a_redial_never_takes_the_set_back_a_game() {
        use melee_modes::tu::setflow_view::{card, set_game_no, SetScreen};
        use melee_modes::tu::slippi_css::LP_SET;
        let lad = Ladder { on: true, phase: LP_SET, mid_set: true, random_stage: true, wins: [1, 0], ..Ladder::default() };
        let game2 = Online { mode: melee_modes::tu::slippi_online::MODE_DIRECT, game: 1, ..Default::default() };
        let mut sf = SetFlowLayer::with_demo(None);
        for _ in 0..INTRO_FRAMES + 5 {
            sf.step(GS_CSS as u8, true, &game2, &lad, &Proc::default());
        }
        assert_eq!(sf.flow, Flow::Ladder);
        assert_eq!(sf.screen(), (SetScreen::Css, None), "game 2's select, after its score card");
        // the re-dial: a new session, its count at 0; the site still says 1-0
        let redial = Online { game: 0, ..game2.clone() };
        assert_eq!(set_game_no(&redial, &lad), 2, "the site's score: game 2");
        sf.step(GS_CSS as u8, true, &redial, &lad, &Proc::default());
        assert_eq!(sf.screen(), (SetScreen::Css, None), "not covered as Waiting");
        let sh = melee_modes::tu::setflow_opt::project(&Proc::default(), &Default::default());
        match card(Flow::Ladder, &lad, &redial, &sh, &sf.log, Some(CardKind::Waiting)) {
            Card::Intro { game_no, score, .. } => assert_eq!((game_no, score), (2, [1, 0]), "GAME 2 · 1-0"),
            c => panic!("{c:?}"),
        }
        // no score from the site either (a count that went back below what the sequence reached): started over, not
        // covered for good
        let none = Ladder { wins: [0, 0], ..lad };
        sf.step(GS_CSS as u8, true, &redial, &none, &Proc::default());
        assert_eq!(sf.screen(), (SetScreen::Css, None), "the safety net: the select, never the Waiting card for good");
        assert_eq!(sf.seq.game_no, 1);
        // the between-games wait (LP_REJOIN, the ladder's own select at count 0, the last game not counted yet): the
        // game number holds, so coming back replays no score card
        let mut sf = SetFlowLayer::with_demo(None);
        for _ in 0..INTRO_FRAMES + 5 {
            sf.step(GS_CSS as u8, true, &game2, &lad, &Proc::default());
        }
        let wait = Ladder { phase: melee_modes::tu::slippi_css::LP_REJOIN, wins: [0, 0], ..lad };
        let ranked = Online { mode: melee_modes::tu::slippi_online::MODE_RANKED, game: 0, ..Default::default() };
        sf.step(GS_CSS as u8, true, &ranked, &wait, &Proc::default());
        assert_eq!(sf.seq.game_no, 2, "no dip in the wait");
        sf.step(GS_CSS as u8, true, &game2, &lad, &Proc::default());
        assert_eq!(sf.screen(), (SetScreen::Css, None), "back: the select, no score card again");
        // the select's own count ahead of the site's (a game ended here, not counted yet) still leads
        assert_eq!(set_game_no(&Online { game: 2, ..game2 }, &lad), 3);
    }

    /// Task 12, Step 5: a run's present log (`MELEE_SETFLOW_PRESENT_LOG=1`) at `MELEE_COVER_AUDIT_LOG` has no cover
    /// violation.
    #[test]
    #[ignore]
    fn cover_audit_on_run_log() {
        let path = std::env::var("MELEE_COVER_AUDIT_LOG").expect("MELEE_COVER_AUDIT_LOG: a run's log path");
        let log = std::fs::read_to_string(&path).expect("the run's log");
        assert!(log.contains("setflow: present tick"), "no present log in {path} (MELEE_SETFLOW_PRESENT_LOG=1)");
        let v = cover_audit(&log);
        assert!(v.is_empty(), "{} violations:\n{}", v.len(), v.join("\n"));
    }

    #[cfg(feature = "real-net")]
    #[test]
    fn demo_off_in_real_net() {
        std::env::set_var("MELEE_SETFLOW_DEMO", "01");
        assert_eq!(demo::from_env(), None);
    }
}
