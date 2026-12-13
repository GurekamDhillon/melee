//! The scripted pad bot: a TEST-ONLY opponent for agent runs and tests (a port of the C build's MELEE_PAD_BOT,
//! pc/platform/gw_script_pad.c `gw_pad_bot_apply`, with per-stage edges, a real recovery, shielding and spacing).
//!
//! It reads the fighters through the script API's read-only accessors (`ScriptGame_FighterI/F`, `LabI`, `HitI/F`)
//! and writes ordinary pad values; it never touches the simulation, and holds no game RNG: its choices come from its
//! own seeded LCG, so one seed and one game play the same pads. Online the pad goes out and rolls back like a
//! human's. Its state is host memory (a field of its driver, no heap, never a static: a rollback load rewinds statics).
//!
//! Built only with the melee crate's `pad-bot` cargo feature (off by default; release.py never sets it, and its audit
//! fails an exe carrying this file's log strings). Without it the requests below log "pad bot not in this build" and
//! are ignored (a numeric MELEE_SLIPPI_NP_PADGEN seed still works). A build with it: an agent lane build with
//! `features: ["pad-bot"]`, or the owner's (real-net release) opponent build:
//! `~/gdws/.venv/bin/python ~/gdws/cli.py build '{"lane": "<lane>", "kind": "owner", "features": ["pad-bot"]}'`.
//!
//! Where it runs (each one needs an explicit variable AND an agent / test run, [`allowed`]):
//! * Slippi netplay (`slippi-netplay`, the online select's match, the in-process match): `MELEE_SLIPPI_NP_PADGEN=bot`
//!   (or `bot:SEED`; a plain number keeps the old random pad generator). Read at frame f, written for f + delay.
//!   Never in a real Unranked / Ranked queue (`--slippi-mm-real` with a mode other than Direct).
//! * Offline (`play --match ...`, windowed or `--headless`): `MELEE_PAD_BOT=<slot>,<channel>,<seed>[;...]` as in the
//!   C (slot 0 = P1; the opponent is the other of slots 0 / 1); it drives that pad channel in a match only, so a pad
//!   script keeps the menus. `MELEE_PAD_BOT_EDGE=<x>` overrides the stage's half-width.
//!
//! Every 3600 reads it logs its counters, and each stock it loses (`pad bot P1: lost a stock ... SD` when nothing hit
//! it in the 5 s before: the SD count the no-SD test reads).

use melee_net::RbInput;

pub const BTN_R: u16 = 0x20;
pub const BTN_A: u16 = 0x100;
pub const BTN_B: u16 = 0x200;
pub const BTN_X: u16 = 0x400;

/// The offline variable (`<slot>,<channel>,<seed>[;...]`).
pub const OFFLINE_ENV: &str = "MELEE_PAD_BOT";

// ------------------------------------------------------------------------------------------------ what it sees

/// One fighter as the bot reads it (the script API's fields).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fighter {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub facing: f32,
    pub hitlag: f32,
    pub percent: f32,
    /// `Fighter.kind` (Ft_Kind_*)
    pub kind: i32,
    /// `Fighter.motion_id` (the action state)
    pub action: i32,
    pub air: bool,
    pub jumps_used: i32,
    pub max_jumps: i32,
    pub hitstun: bool,
    /// the move's interrupt window is open (`allow_interrupt`, IASA)
    pub iasa: bool,
    pub stocks: i32,
    pub falls: i32,
    /// the active hitboxes: centre x, y and radius
    pub hits: [Option<(f32, f32, f32)>; 4],
}

/// What the bot reads each frame: its fighter, the opponent's, and the stage (ground kind).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub me: Option<Fighter>,
    pub opp: Option<Fighter>,
    pub grkind: i32,
}

/// One pad sample (raw values, as `PADStatus` / the wire carry them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    pub buttons: u16,
    pub sx: i8,
    pub sy: i8,
    pub cx: i8,
    pub cy: i8,
    pub tr: u8,
}

impl Pad {
    fn stick(sx: i32, sy: i32) -> Pad {
        Pad { sx: sx.clamp(-100, 100) as i8, sy: sy.clamp(-100, 100) as i8, ..Pad::default() }
    }
    fn press(buttons: u16, sx: i32, sy: i32) -> Pad {
        Pad { buttons, ..Pad::stick(sx, sy) }
    }
    /// As the session's input (`play_net::input_of` of the same PADStatus).
    pub fn input(&self) -> RbInput {
        RbInput { present: 1, is_raw: 1, confirmed: 1, buttons: self.buttons as u32, raw: [self.sx, self.sy, self.cx, self.cy], pad_r: self.tr, ..RbInput::default() }
    }
    /// Into a pad channel (connected).
    pub fn write(&self, st: &mut melee_types::PADStatus) {
        *st = melee_types::PADStatus::zeroed();
        st.button = self.buttons;
        st.stickX = self.sx;
        st.stickY = self.sy;
        st.substickX = self.cx;
        st.substickY = self.cy;
        st.triggerRight = self.tr;
        st.err = 0;
    }
}

// ------------------------------------------------------------------------------------------------ stages

/// A stage as the bot keeps to it: the main platform's half-width (its ledges at +-edge) and its top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub edge: f32,
    pub ground: f32,
}

/// Ground kinds (`stage_info.grkind`, Gr_Kind_*) of the legal stages.
pub const GR_STORY: i32 = 10;
pub const GR_IZUMI: i32 = 12;
pub const GR_PSTADIUM: i32 = 16;
pub const GR_OLDPUPUPU: i32 = 28;
pub const GR_BATTLE: i32 = 36;
pub const GR_LAST: i32 = 37;

/// The legal stages' ledges (x of the ledge, y of the stage top at it); any other stage: Battlefield's (the C's
/// MELEE_PAD_BOT_EDGE default was 62 on Battlefield). `edge_env` (MELEE_PAD_BOT_EDGE) overrides the half-width.
pub fn stage_of(grkind: i32, edge_env: Option<f32>) -> Stage {
    let s = match grkind {
        GR_BATTLE => Stage { edge: 68.4, ground: 0.0 },
        GR_LAST => Stage { edge: 85.57, ground: 0.0 },
        GR_OLDPUPUPU => Stage { edge: 77.27, ground: 0.0 },
        GR_STORY => Stage { edge: 56.0, ground: -3.5 },
        GR_IZUMI => Stage { edge: 63.35, ground: 0.62 },
        GR_PSTADIUM => Stage { edge: 87.75, ground: 0.0 },
        _ => Stage { edge: 62.0, ground: 0.0 },
    };
    match edge_env {
        Some(e) if e > 10.0 => Stage { edge: e, ..s },
        _ => s,
    }
}

// ------------------------------------------------------------------------------------------------ characters

const FT_MARIO: i32 = 0;
const FT_FOX: i32 = 1;
const FT_CAPTAIN: i32 = 2;
const FT_DONKEY: i32 = 3;
const FT_NESS: i32 = 8;
const FT_SEAK: i32 = 7;
const FT_PIKACHU: i32 = 12;
const FT_SAMUS: i32 = 13;
const FT_PURIN: i32 = 15;
const FT_MEWTWO: i32 = 16;
const FT_ZELDA: i32 = 19;
const FT_FALCO: i32 = 22;
const FT_PICHU: i32 = 23;
const FT_GANON: i32 = 25;

/// How a character recovers with up-B.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpB {
    /// a charge, then a dash in the stick's direction (Fox, Falco; Sheik, Zelda, Mewtwo, Pikachu, Pichu teleport /
    /// zip the same way): aimed at the ledge
    Aimed,
    /// up and a little toward the stage (most of the cast)
    Up,
    /// none worth using (Jigglypuff's Sing, Ness's PK Thunder needs steering): jumps only
    None,
}

pub fn up_b(kind: i32) -> UpB {
    match kind {
        FT_FOX | FT_FALCO | FT_SEAK | FT_ZELDA | FT_MEWTWO | FT_PIKACHU | FT_PICHU => UpB::Aimed,
        FT_PURIN | FT_NESS => UpB::None,
        _ => UpB::Up,
    }
}

/// How far (to the ledge point) the aimed up-B reaches, about; the others go when they fall to the ledge's height.
fn up_b_reach(kind: i32) -> f32 {
    match kind {
        FT_FOX => 70.0,
        FT_FALCO => 50.0,
        FT_MEWTWO | FT_ZELDA | FT_SEAK => 55.0,
        _ => 35.0,
    }
}

/// The bot's ground special: Fox / Falco shine (down-B); neutral-B for most; none for the charge specials that hold
/// the fighter until a shield cancels them (DK, Samus, Sheik's needles, Mewtwo's shadow ball) or travel (rollout).
fn special(kind: i32) -> Option<(i32, i32)> {
    match kind {
        FT_FOX | FT_FALCO => Some((0, -80)),
        FT_DONKEY | FT_SAMUS | FT_SEAK | FT_MEWTWO | FT_PURIN | FT_ZELDA => None,
        FT_MARIO | FT_CAPTAIN | FT_GANON => Some((0, 0)),
        _ => Some((0, 0)),
    }
}

// ------------------------------------------------------------------------------------------------ action states

const AS_REBIRTH_WAIT: i32 = 13;
const AS_WAIT: i32 = 14;
const AS_FALL_SPECIAL: i32 = 35;
const AS_FALL_SPECIAL_B: i32 = 37;
const AS_SQUAT: i32 = 39;
const AS_SQUAT_RV: i32 = 41;
const AS_OTTOTTO: i32 = 245;
const AS_OTTOTTO_WAIT: i32 = 246;
const AS_ATTACK_FIRST: i32 = 44; // Attack11
const AS_ATTACK_LAST: i32 = 69; // AttackAirLw
const AS_CLIFF_FIRST: i32 = 252; // CliffCatch
const AS_CLIFF_LAST: i32 = 263; // CliffJumpQuick2
const AS_SPECIAL_FIRST: i32 = 341;

fn dead(a: i32) -> bool {
    (0..=AS_REBIRTH_WAIT).contains(&a)
}
/// Standing, walking, dashing / running, crouching, teetering on an edge (Ottotto, OttottoWait).
fn actionable(a: i32) -> bool {
    matches!(a, AS_WAIT..=17 | 20..=23 | AS_SQUAT..=AS_SQUAT_RV | AS_OTTOTTO..=AS_OTTOTTO_WAIT)
}
fn attacking(a: i32) -> bool {
    (AS_ATTACK_FIRST..=AS_ATTACK_LAST).contains(&a) || a >= AS_SPECIAL_FIRST
}

// ------------------------------------------------------------------------------------------------ plans

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Press,
    /// a short hop: then wait to be airborne
    Jump,
    /// the character's ground special (or a jab when it has none)
    Special,
    /// crouch (held), then the next step at once: a down tilt from a held crouch is not read as a down smash
    Crouch,
}

/// One move: buttons, stick (x is a multiple of the facing), frames held.
#[derive(Clone, Copy, Debug)]
struct Step {
    btn: u16,
    sx: i32,
    sy: i32,
    hold: u32,
    kind: Kind,
}

const fn st(btn: u16, sx: i32, sy: i32, hold: u32) -> Step {
    Step { btn, sx, sy, hold, kind: Kind::Press }
}
const JAB: Step = st(BTN_A, 0, 0, 2);
const FTILT: Step = st(BTN_A, 45, 0, 2);
const UTILT: Step = st(BTN_A, 0, 50, 2);
const CROUCH: Step = Step { btn: 0, sx: 0, sy: -70, hold: 4, kind: Kind::Crouch };
const DTILT: Step = st(BTN_A, 0, -70, 2);
const FSMASH: Step = st(BTN_A, 100, 0, 2);
const USMASH: Step = st(BTN_A, 0, 100, 2);
const DSMASH: Step = st(BTN_A, 0, -100, 2);
const SPECIAL: Step = Step { btn: BTN_B, sx: 0, sy: 0, hold: 3, kind: Kind::Special };
const HOP: Step = Step { btn: BTN_X, sx: 0, sy: 0, hold: 1, kind: Kind::Jump };
const NAIR: Step = st(BTN_A, 0, 0, 2);
const FAIR: Step = st(BTN_A, 80, 0, 2);
const BAIR: Step = st(BTN_A, -80, 0, 2);
const UAIR: Step = st(BTN_A, 0, 80, 2);

/// A fixed move chain and the spacing it is thrown from (distance to the opponent, low and high).
struct Plan {
    steps: &'static [Step],
    lo: f32,
    hi: f32,
    air: bool,
    weight: u32,
}

const PLANS: &[Plan] = &[
    Plan { steps: &[JAB, JAB, JAB], lo: 0.0, hi: 11.0, air: false, weight: 6 },
    Plan { steps: &[JAB, FTILT], lo: 0.0, hi: 12.0, air: false, weight: 4 },
    Plan { steps: &[FTILT, JAB, CROUCH, DTILT], lo: 6.0, hi: 15.0, air: false, weight: 5 },
    Plan { steps: &[UTILT, UTILT], lo: 0.0, hi: 10.0, air: false, weight: 3 },
    Plan { steps: &[CROUCH, DTILT, FTILT], lo: 4.0, hi: 14.0, air: false, weight: 3 },
    Plan { steps: &[FSMASH], lo: 8.0, hi: 18.0, air: false, weight: 2 },
    Plan { steps: &[USMASH], lo: 0.0, hi: 10.0, air: false, weight: 1 },
    Plan { steps: &[DSMASH, JAB], lo: 0.0, hi: 14.0, air: false, weight: 1 },
    Plan { steps: &[SPECIAL, JAB], lo: 0.0, hi: 12.0, air: false, weight: 2 },
    Plan { steps: &[HOP, NAIR, FAIR], lo: 4.0, hi: 16.0, air: true, weight: 2 },
    Plan { steps: &[HOP, FAIR], lo: 8.0, hi: 20.0, air: true, weight: 2 },
    Plan { steps: &[HOP, UAIR, BAIR], lo: 0.0, hi: 10.0, air: true, weight: 1 },
];

/// How close to its edge the bot plays on the ground (it never walks or dashes past edge - this).
const EDGE_MARGIN: f32 = 14.0;
/// Aerial plans only this far inside the edges.
const AIR_MARGIN: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Approach,
    Press,
    Wait,
}

/// A line to log (the caller formats it: the bot itself never allocates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Note {
    LostStock { falls: i32, sd: bool, x: f32, y: f32, action: i32, read: u64 },
    Counters,
}

/// The bot's counters (logged).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub reads: u64,
    pub plans: u64,
    pub steps: u64,
    pub shields: u64,
    pub jumps: u64,
    pub up_bs: u64,
    pub ledges: u64,
    pub excursions: u64,
    pub lost: u32,
    pub sds: u32,
    pub opp_lost: u32,
}

/// The bot: one fighter slot against another.
#[derive(Clone, Debug)]
pub struct Bot {
    pub slot: i32,
    pub opp: i32,
    rng: u32,
    edge_env: Option<f32>,
    pub c: Counters,
    plan: usize,
    step: usize,
    phase: Phase,
    hold: u32,
    t: u32,
    pause: u32,
    retreat: u32,
    shield: u32,
    /// frames left of a full hop's held jump (onto the platform the opponent stands on)
    climb: u32,
    /// reads spent standing with nothing to do (an opponent out of reach), and the walk that breaks such a stall
    idle: u32,
    wander: u32,
    /// reads spent pushing the stick on the ground without moving (a walk into a platform's edge stops there), and
    /// the x it stood at
    stuck: u32,
    last_x: f32,
    /// a climb's double jump is still to come (at the full hop's top, when the platform is still above)
    going_up: bool,
    /// `MELEE_PAD_BOT_EXCURSION=N` (the recovery test): every N reads, off the nearest edge on purpose; every other
    /// time it also burns its double jump outward first, so the up-B has to make it
    pub excursion: Option<u64>,
    exc: u8,
    exc_due: bool,
    exc_side: i32,
    exc_t: u32,
    last_jump: Option<u64>,
    up_b_at: Option<u64>,
    /// the aimed up-B's target, chosen at its press and kept through the charge (it must not flip mid-charge)
    up_b_target: (f32, f32),
    ledge_t: u32,
    last_hit: u64,
    falls: i32,
    opp_falls: i32,
    note: Option<Note>,
}

impl Bot {
    pub fn new(slot: i32, opp: i32, seed: u32, edge_env: Option<f32>) -> Bot {
        Bot {
            slot,
            opp,
            rng: seed.wrapping_mul(2654435761).wrapping_add(12345),
            edge_env,
            c: Counters::default(),
            plan: 0,
            step: 0,
            phase: Phase::Approach,
            hold: 0,
            t: 0,
            pause: 0,
            retreat: 0,
            shield: 0,
            climb: 0,
            idle: 0,
            wander: 0,
            stuck: 0,
            last_x: 0.0,
            going_up: false,
            excursion: None,
            exc: 0,
            exc_due: false,
            exc_side: 1,
            exc_t: 0,
            last_jump: None,
            up_b_at: None,
            up_b_target: (0.0, 0.0),
            ledge_t: 0,
            last_hit: 0,
            falls: -1,
            opp_falls: -1,
            note: None,
        }
    }

    fn rand(&mut self) -> u32 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        self.rng >> 8
    }

    /// The line to log after the last step, if any.
    pub fn take_note(&mut self) -> Option<Note> {
        self.note.take()
    }

    fn reset_plan(&mut self) {
        self.phase = Phase::Approach;
        self.hold = 0;
        self.t = 0;
        self.climb = 0;
        self.going_up = false;
    }

    /// This frame's pad, or None outside a match (the fighters are not there): the caller leaves the pad alone.
    pub fn step(&mut self, v: &View) -> Option<Pad> {
        let (Some(me), Some(op)) = (v.me, v.opp) else {
            self.reset_plan();
            self.falls = -1;
            self.opp_falls = -1;
            return None;
        };
        self.c.reads += 1;
        let now = self.c.reads;
        // hitstun only: an attacker's own hitlag (the bot's hits) is not being hit
        if me.hitstun {
            self.last_hit = now;
        }
        if self.falls >= 0 && me.falls > self.falls {
            self.c.lost += 1;
            let sd = now.saturating_sub(self.last_hit) > 300 || self.last_hit == 0;
            if sd {
                self.c.sds += 1;
            }
            self.note = Some(Note::LostStock { falls: me.falls, sd, x: me.x, y: me.y, action: me.action, read: now });
        }
        self.falls = me.falls;
        if self.opp_falls >= 0 && op.falls > self.opp_falls {
            self.c.opp_lost += 1;
        }
        self.opp_falls = op.falls;
        if self.note.is_none() && now % 3600 == 0 {
            self.note = Some(Note::Counters);
        }
        let stage = stage_of(v.grkind, self.edge_env);
        let p = self.decide(&me, &op, stage, now);
        // a stall (an opponent out of reach, a respawn wait) breaks after 5 s: a short walk to the centre
        if p == Pad::default() && !me.air && self.phase == Phase::Approach {
            self.idle += 1;
            if self.idle > 300 {
                self.idle = 0;
                self.wander = 40;
            }
        } else {
            self.idle = 0;
        }
        // walking into a platform's edge (the walk teeters there, the opponent across the gap): after 1.5 s, the
        // stall breaker (it drops through)
        if !me.air && self.phase == Phase::Approach && p.sx != 0 && p.buttons == 0 && (me.x - self.last_x).abs() < 0.05 {
            self.stuck += 1;
            if self.stuck > 90 {
                self.stuck = 0;
                self.wander = 40;
            }
        } else {
            self.stuck = 0;
        }
        self.last_x = me.x;
        Some(p)
    }

    fn decide(&mut self, me: &Fighter, op: &Fighter, s: Stage, now: u64) -> Pad {
        let center = if me.x > 0.0 { -1 } else { 1 };
        if dead(me.action) {
            self.reset_plan();
            self.up_b_at = None;
            return Pad::default();
        }
        if !me.air {
            self.up_b_at = None;
        }
        // on the ledge: wait out the catch, then climb (stick toward the stage); jump up if it is still there
        if (AS_CLIFF_FIRST..=AS_CLIFF_LAST).contains(&me.action) {
            self.reset_plan();
            self.up_b_at = None; // so does the ledge (a ledge hang reads as airborne)
            if self.ledge_t == 0 {
                self.c.ledges += 1;
            }
            self.ledge_t += 1;
            return match self.ledge_t {
                0..=9 => Pad::default(),
                10..=44 => Pad::stick(center * 100, 0),
                t if t % 8 == 0 => Pad::press(BTN_X, 0, 0),
                _ => Pad::default(),
            };
        }
        self.ledge_t = 0;
        // hit: drift toward the stage (it reads as DI / survival drift); nothing else can act
        // (hitstun only: the bot's own hitlag, its hit landing or its shield blocking, is not being hit)
        if me.hitstun {
            self.reset_plan();
            self.shield = 0;
            self.up_b_at = None; // a hit gives the up-B back
            return if me.x.abs() > s.edge - 20.0 || me.y < s.ground { Pad::stick(home(me, s) * 100, 0) } else { Pad::default() };
        }
        if let Some(n) = self.excursion.filter(|&n| n > 0) {
            if now % n == 0 {
                self.exc_due = true;
            }
            // (from the main stage only: off a platform's end is not off the stage)
            if self.exc == 0 && self.exc_due && !me.air && actionable(me.action) && me.y < s.ground + 5.0 {
                self.exc_due = false;
                self.c.excursions += 1;
                self.exc = if self.c.excursions % 2 == 1 { 1 } else { 2 };
                self.exc_side = if me.x >= 0.0 { 1 } else { -1 };
                self.exc_t = 0;
                self.reset_plan();
            }
            if self.exc > 0 {
                self.exc_t += 1;
                if self.exc_t > 300 {
                    self.exc = 0;
                } else if !me.air {
                    return Pad::stick(self.exc_side * 100, 0);
                } else if self.exc == 2 && up_b(me.kind) == UpB::None {
                    self.exc = 0; // no up-B to come back with: never burn the jump
                } else if self.exc == 2 && me.vy <= 0.0 && me.jumps_used < me.max_jumps && me.x.abs() > s.edge && me.y < s.ground - 15.0 {
                    // (under the ledge's height first: the jump spent there leaves the up-B to make it)
                    self.exc = 0;
                    self.last_jump = Some(now);
                    return Pad::press(BTN_X, self.exc_side * 100, 0);
                } else if self.exc == 2 && (me.x.abs() <= s.edge || me.y >= s.ground - 15.0) {
                    return Pad::stick(self.exc_side * 100, 0);
                } else {
                    self.exc = 0;
                }
            }
        }
        // off the stage: past a ledge, or well under the stage's top (a landing frame reads a few units under it)
        let off = me.air && (me.x.abs() > s.edge - 1.0 || me.y < s.ground - 12.0);
        if off {
            self.reset_plan();
            self.shield = 0;
            return self.recover(me, s, now);
        }
        // in a special we did not ask for as a move (a press that read as one; a plan's own special is in Wait):
        // never a stick away from the stage, which would aim it
        // (Kirby's and Jigglypuff's midair jumps are their own special-numbered states: not this)
        let multi_jump = me.max_jumps > 2 && me.air;
        if me.action >= AS_SPECIAL_FIRST && self.phase == Phase::Approach && !multi_jump {
            return if me.air { Pad::stick(center * 80, 50) } else { Pad::default() };
        }
        // after an up-B (special fall), or drifting near the edge in the air: steer in
        if me.air && ((AS_FALL_SPECIAL..=AS_FALL_SPECIAL_B).contains(&me.action) || (me.x.abs() > s.edge - 18.0 && self.phase != Phase::Press)) {
            if self.phase == Phase::Approach {
                return Pad::stick(center * 100, 0);
            }
        }
        // shield an attack that reaches us
        let threat = op.hits.iter().flatten().any(|&(hx, hy, r)| {
            let (dx, dy) = (hx - me.x, hy - (me.y + 8.0));
            dx * dx + dy * dy < (r + 12.0) * (r + 12.0)
        }) || (attacking(op.action) && (op.x - me.x).abs() < 18.0 && (op.y - me.y).abs() < 14.0);
        if !me.air && threat && self.shield == 0 && self.phase != Phase::Press && (actionable(me.action) || me.iasa) {
            self.shield = 10;
            self.c.shields += 1;
            self.reset_plan();
        }
        if self.shield > 0 {
            if me.air {
                self.shield = 0;
            } else {
                self.shield -= 1;
                if self.shield == 0 && threat {
                    self.shield = 4; // keep it up while the hitbox is out
                }
                return Pad { buttons: BTN_R, tr: 255, ..Pad::default() };
            }
        }
        if self.pause > 0 {
            self.pause -= 1;
            return Pad::default();
        }
        if self.wander > 0 {
            self.wander -= 1;
            // on a platform (a centred one, Yoshi's Story's top, is all within the walk's |x| <= 8): drop through
            if !me.air && me.y > s.ground + 10.0 {
                return Pad::stick(0, if self.wander % 8 < 2 && (actionable(me.action) || me.iasa) { -100 } else { 0 });
            }
            if !me.air && me.x.abs() > 8.0 {
                return Pad::stick(center * 60, 0);
            }
            self.wander = 0;
        }
        let dir = if op.x >= me.x { 1 } else { -1 };
        let fdir = if me.facing >= 0.0 { 1 } else { -1 };
        let dist = (op.x - me.x).abs();
        let dy = op.y - me.y;
        if self.climb > 0 {
            // X held through the jump squat (a full hop; stick neutral: no turn), then released (the next press is an edge)
            self.climb -= 1;
            if self.climb == 0 {
                self.pause = 2;
                return Pad::default();
            }
            return Pad::press(BTN_X, 0, 0);
        }
        // the stage bounds the bot keeps to: inside edge - margin; never toward the edge past it
        let lim = s.edge - EDGE_MARGIN;
        let can_go = |d: i32| !((d > 0 && me.x >= lim) || (d < 0 && me.x <= -lim));
        if self.retreat > 0 {
            self.retreat -= 1;
            if !me.air && can_go(-dir) && dist < 40.0 {
                return Pad::stick(-dir * if self.retreat % 16 < 8 { 60 } else { 100 }, 0);
            }
            self.retreat = 0;
        }
        match self.phase {
            Phase::Approach => {
                if me.air && self.going_up && me.vy <= 0.0 && me.y < op.y - 4.0 && me.jumps_used < me.max_jumps && me.x.abs() < s.edge - 10.0
                    && self.last_jump.map_or(true, |j| now - j > 12)
                {
                    // one double jump; Kirby and Jigglypuff keep jumping while the platform is above
                    self.going_up = me.max_jumps > 2;
                    self.last_jump = Some(now);
                    self.c.jumps += 1;
                    return Pad::press(BTN_X, dir * 40, 0);
                }
                if !me.air {
                    self.going_up = false;
                }
                if me.air {
                    // landing first: every plan starts on the ground (toward the opponent, inside the edges)
                    // (up to a platform's opponent: drift to it, short of the ledge's x)
                    let onto = !op.air && op.y > s.ground + 10.0 && op.y > me.y - 5.0 && (op.x - me.x).abs() > 3.0;
                    if onto && (me.x.abs() < s.edge - 3.0 || dir == center) {
                        return Pad::stick(dir * 50, 0);
                    }
                    return Pad::stick(if can_go(dir) && me.x.abs() < s.edge - 18.0 { dir * 40 } else { center * 60 }, 0);
                }
                // (a platform reaching past the ledge's x, Yoshi's Story's side ones, is still on the stage)
                let op_off = (op.x.abs() > s.edge + 2.0 && (op.air || op.y < s.ground + 5.0)) || op.y < s.ground - 6.0;
                if dead(op.action) || op_off {
                    // the opponent is off the stage or respawning: hold the centre, wait
                    return if me.x.abs() > s.edge * 0.5 { Pad::stick(center * 60, 0) } else { Pad::default() };
                }
                // the opponent stands on a platform above: under it, then a full hop up (drifting to it)
                // (from our edge limit when the platform reaches past it: the hop drifts the rest of the way)
                if dy > 15.0 && !op.air && op.x.abs() < s.edge + 4.0 {
                    if dist > 6.0 && can_go(dir) {
                        return Pad::stick(dir * if dist > 30.0 { 100 } else { 60 }, 0);
                    }
                    if dist > 25.0 {
                        return Pad::default();
                    }
                    if (actionable(me.action) || me.iasa) && !matches!(me.action, 20..=23) {
                        self.climb = 10;
                        self.going_up = true;
                        self.c.jumps += 1;
                        return Pad::press(BTN_X, 0, 0);
                    }
                    return Pad::default();
                }
                // we stand on a platform above it: drop through (a down tap from neutral)
                if dy < -15.0 && me.y > s.ground + 10.0 {
                    self.t += 1;
                    return Pad::stick(0, if self.t % 8 < 2 && (actionable(me.action) || me.iasa) { -100 } else { 0 });
                }
                if self.t == 0 {
                    self.plan = self.pick(me, s);
                }
                self.t += 1;
                let p = &PLANS[self.plan];
                if dist > p.hi {
                    if !can_go(dir) {
                        // the opponent stands past our edge limit: wait at the limit (after a while, another plan)
                        if self.t > 90 {
                            self.t = 0;
                        }
                        return Pad::default();
                    }
                    return Pad::stick(dir * if dist > p.hi + 30.0 || fdir != dir { 100 } else { 55 }, 0);
                }
                if dist < p.lo && can_go(-dir) && self.t < 40 {
                    // too close for this move: step back
                    return Pad::stick(-dir * 50, 0);
                }
                if fdir != dir {
                    // turn to face (a small tap: a turn, not a dash)
                    return Pad::stick(dir * 30, 0);
                }
                if !(matches!(me.action, AS_WAIT..=17 | AS_SQUAT..=AS_SQUAT_RV | AS_OTTOTTO..=AS_OTTOTTO_WAIT) || me.iasa && !matches!(me.action, 20..=23)) {
                    // stop first (a press out of a dash or run is a dash attack)
                    return Pad::default();
                }
                if p.air && me.x.abs() > s.edge - AIR_MARGIN {
                    self.t = 0;
                    return Pad::default();
                }
                self.step = 0;
                self.hold = 0;
                self.t = 0;
                self.phase = Phase::Press;
                self.c.plans += 1;
                self.press(me, fdir)
            }
            Phase::Press => self.press(me, fdir),
            Phase::Wait => {
                self.t += 1;
                let p = &PLANS[self.plan];
                let cur = p.steps[self.step];
                let done = || {
                    if cur.kind == Kind::Jump {
                        me.air
                    } else if me.air {
                        // an aerial is over when the fighter is back in a jump / fall state (25..=34)
                        self.t >= 4 && (me.iasa || (25..=34).contains(&me.action))
                    } else {
                        self.t >= 4 && (me.iasa || actionable(me.action))
                    }
                };
                if cur.kind == Kind::Jump && me.air && self.t >= 3 || cur.kind != Kind::Jump && done() {
                    if self.step + 1 >= p.steps.len() || (p.air && !me.air) {
                        return self.end_plan(me, s, dir);
                    }
                    self.step += 1;
                    self.hold = 0;
                    self.phase = Phase::Press;
                    self.c.steps += 1;
                    return self.press(me, fdir);
                }
                if self.t > 70 || (p.air && self.step > 0 && !me.air && self.t > 4) {
                    return self.end_plan(me, s, dir);
                }
                // an aerial plan: drift toward the centre when the edge is near, else hold still
                if me.air && me.x.abs() > s.edge - 24.0 {
                    return Pad::stick(center * 70, 0);
                }
                Pad::default()
            }
        }
    }

    fn pick(&mut self, me: &Fighter, s: Stage) -> usize {
        let room = me.x.abs() < s.edge - AIR_MARGIN;
        let ok = |p: &Plan| (!p.air || room) && (!p.steps.iter().any(|st| st.kind == Kind::Special) || special(me.kind).is_some());
        let total: u32 = PLANS.iter().filter(|p| ok(p)).map(|p| p.weight).sum();
        let mut r = self.rand() % total.max(1);
        for (i, p) in PLANS.iter().enumerate() {
            if !ok(p) {
                continue;
            }
            if r < p.weight {
                return i;
            }
            r -= p.weight;
        }
        0
    }

    fn press(&mut self, me: &Fighter, fdir: i32) -> Pad {
        let cur = PLANS[self.plan].steps[self.step];
        let (sx, sy) = match cur.kind {
            Kind::Special => special(me.kind).unwrap_or((0, 0)),
            _ => (cur.sx * fdir, cur.sy),
        };
        let btn = if cur.kind == Kind::Special && special(me.kind).is_none() { BTN_A } else { cur.btn };
        self.hold += 1;
        if self.hold >= cur.hold {
            self.phase = Phase::Wait;
            self.t = 0;
            if cur.kind == Kind::Crouch && self.step + 1 < PLANS[self.plan].steps.len() {
                self.step += 1;
                self.hold = 0;
                self.phase = Phase::Press;
                self.c.steps += 1;
            }
        }
        Pad::press(btn, sx, sy)
    }

    fn end_plan(&mut self, me: &Fighter, s: Stage, dir: i32) -> Pad {
        self.reset_plan();
        // a third of the time, back off a little (never toward an edge past the margin)
        let r = self.rand();
        if r % 3 == 0 && me.x.abs() < s.edge - EDGE_MARGIN - 20.0 {
            self.retreat = 10 + (r >> 4) % 30;
        } else {
            self.pause = 2 + (r >> 4) % 6;
        }
        let _ = dir;
        Pad::default()
    }

    /// Off the stage: drift in, jump (every jump, spaced), then up-B toward the nearest ledge.
    fn recover(&mut self, me: &Fighter, s: Stage, now: u64) -> Pad {
        let side = if me.x > 0.0 { 1.0 } else { -1.0 };
        let center = home(me, s);
        let ledge_x = side * s.edge;
        let gap = me.x.abs() - s.edge; // < 0: under the stage
        let upb = up_b(me.kind);
        // in the up-B (a special state since we pressed it): keep the aim, the charge reads it at its end
        if let Some(t0) = self.up_b_at {
            if me.action >= AS_SPECIAL_FIRST && now - t0 < 120 {
                return self.aim(me, s, upb, Some(self.up_b_target));
            }
            if (AS_FALL_SPECIAL..=AS_FALL_SPECIAL_B).contains(&me.action) {
                return Pad::stick(center * 100, 0);
            }
        }
        let jumps_left = me.jumps_used < me.max_jumps;
        let falling = me.vy <= 0.5;
        if jumps_left && falling && self.last_jump.map_or(true, |j| now - j > 12) && (me.y < s.ground + 25.0 || gap > 35.0) {
            self.last_jump = Some(now);
            self.c.jumps += 1;
            return Pad::press(BTN_X, center * 100, 0);
        }
        if !jumps_left && self.up_b_at.is_none() && upb != UpB::None && falling {
            let (dx, dy) = (ledge_x - me.x, s.ground - me.y);
            let reach = (dx * dx + dy * dy).sqrt();
            let _ = reach;
            let target = aim_target(me, s);
            let go = match upb {
                // the target it would aim at within the up-B's reach, and either low (at or under the ledge's height) or
                // far enough out that drifting in will not do; else it drifts in and falls closer. Under 25 units
                // below the stage's top it goes whatever the distance.
                UpB::Aimed => {
                    let (tdx, tdy) = (target.0 - me.x, target.1 - me.y);
                    let d = (tdx * tdx + tdy * tdy).sqrt();
                    (d < up_b_reach(me.kind) && (me.y < s.ground + 10.0 || gap > up_b_reach(me.kind) * 0.5)) || me.y < s.ground - 25.0
                }
                _ => me.y < s.ground + 8.0,
            };
            if go {
                self.up_b_at = Some(now);
                self.up_b_target = target;
                self.c.up_bs += 1;
                // the press itself straight up (a stick under the special threshold reads as side-B or down-B); the
                // aim follows on the charge's frames (Fox / Falco read it at the charge's end, the teleports later)
                let mut p = if upb == UpB::Aimed { Pad::stick(0, 90) } else { self.aim(me, s, upb, None) };
                p.buttons = BTN_B;
                return p;
            }
        }
        Pad::stick(center * 100, 0)
    }

    /// The up-B's stick: aimed at a point just above the ledge (from under the stage: out and up), else up and in.
    fn aim(&self, me: &Fighter, s: Stage, upb: UpB, target: Option<(f32, f32)>) -> Pad {
        match upb {
            UpB::Aimed => {
                let (tx, ty) = target.unwrap_or_else(|| aim_target(me, s));
                let (dx, dy) = (tx - me.x, ty - me.y);
                let n = (dx * dx + dy * dy).sqrt().max(0.001);
                Pad::stick((dx / n * 95.0) as i32, (dy / n * 95.0) as i32)
            }
            // up and in, more in the farther out it starts (an up-B angled by the stick: Marth, Roy, Mario...)
            _ => {
                let gap = me.x.abs() - s.edge;
                let sx = (45.0 + gap * 1.5).clamp(45.0, 85.0) as i32;
                Pad::stick(home(me, s) * sx, if sx > 60 { 70 } else { 90 })
            }
        }
    }
}

/// The aimed up-B's target: from below the stage's top, just above the ledge; from above it, onto the stage well
/// inside (the ledge may be taken, and a dash down past it falls).
fn aim_target(me: &Fighter, s: Stage) -> (f32, f32) {
    let side = if me.x > 0.0 { 1.0 } else { -1.0 };
    if me.y > s.ground + 5.0 {
        (side * (s.edge - 20.0), s.ground + 5.0)
    } else {
        (side * (s.edge + 2.0), s.ground + 12.0)
    }
}

/// The way back, horizontally: toward the centre, except under the stage (below its top, inside the ledges), where
/// the way up is out past the nearest ledge first (toward the centre runs into the underside).
fn home(me: &Fighter, s: Stage) -> i32 {
    let side = if me.x > 0.0 { 1 } else { -1 };
    if me.y < s.ground - 6.0 && me.x.abs() < s.edge + 4.0 {
        side
    } else {
        -side
    }
}

// ------------------------------------------------------------------------------------------------ gating

/// What `MELEE_SLIPPI_NP_PADGEN` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadGen {
    /// the session's random pad generator (`rb_gen`) with this seed
    Seed(u32),
    /// the bot, with its own seed
    Bot(u32),
}

/// `7` -> Seed(7); `bot` -> Bot(1); `bot:5` / `bot,5` -> Bot(5); anything else -> None.
pub fn parse_padgen(v: &str) -> Option<PadGen> {
    let v = v.trim();
    if let Some(rest) = v.strip_prefix("bot") {
        let rest = rest.trim_start_matches([':', ',', '=']);
        return if rest.is_empty() { Some(PadGen::Bot(1)) } else { rest.parse().ok().map(PadGen::Bot) };
    }
    v.parse().ok().map(PadGen::Seed)
}

/// May the bot drive here? Only in an agent / test run (agent_direct::agent_run: a pad script, a hidden window, the
/// agent Direct opt-in; or a headless run), and never in a real matchmaking queue (real-net Unranked / Ranked: a
/// Direct, a mock or a loopback pairing only). `Err` is the line to log.
pub fn allowed(agent: bool, real_mm: bool, mode: i32) -> Result<(), &'static str> {
    if !agent {
        return Err("pad bot refused: not an agent / test run (a pad script, MELEE_WINDOW_HIDDEN=1 or MELEE_AGENT_SLIPPI_DIRECT; offline also --headless)");
    }
    if real_mm && mode != melee_modes::tu::slippi_online::MODE_DIRECT {
        return Err("pad bot refused: a real Unranked / Ranked queue (Direct, mock and loopback matches only)");
    }
    Ok(())
}

/// The bot of a netplay match from its args (`--padgen bot[:SEED]`, slippi-netplay's form; `--mm-real`, `--mm-mode`),
/// or None (not asked, or refused: logged with `tag`).
pub fn for_netplay(args: &[String], local: u8, remote: u8, tag: &str) -> Option<Bot> {
    let v = crate::slippi_np::arg_value(args, "--padgen")?;
    let seed = match parse_padgen(&v) {
        Some(PadGen::Bot(seed)) => seed,
        Some(PadGen::Seed(_)) => return None,
        None => {
            eprintln!("melee: {tag}: --padgen {v}: not a seed, `bot` or `bot:SEED` (no generated pads)");
            return None;
        }
    };
    // a real queue: real-net matchmaking, or a YouGame rooms route (an external queue, unless its URL is loopback)
    let route = crate::slippi_np::arg_value(args, "--route");
    let yougame = matches!(route.as_deref(), Some("yougame" | "blend"))
        && !crate::slippi_np::arg_value(args, "--mm").is_some_and(|u| u.contains("127.0.0.1") || u.contains("localhost"));
    let real = args.iter().any(|a| a == "--mm-real") || yougame;
    let mode = crate::agent_direct::mm_mode(crate::slippi_np::arg_value(args, "--mm-mode").as_deref());
    match allowed(crate::agent_direct::agent_run(), real, mode) {
        Ok(()) => {
            eprintln!("melee: {tag}: pad bot drives port {} against port {} (seed {seed}; TEST-ONLY)", local + 1, remote + 1);
            let mut b = Bot::new(local as i32, remote as i32, seed, edge_env());
            b.excursion = excursion_env();
            Some(b)
        }
        Err(e) => {
            eprintln!("melee: {tag}: {e}");
            None
        }
    }
}

fn excursion_env() -> Option<u64> {
    std::env::var("MELEE_PAD_BOT_EXCURSION").ok().and_then(|v| v.trim().parse().ok())
}

fn edge_env() -> Option<f32> {
    std::env::var("MELEE_PAD_BOT_EDGE").ok().and_then(|v| v.trim().parse().ok())
}

// ------------------------------------------------------------------------------------------------ reading the game

fn fighter(slot: i32) -> Option<Fighter> {
    use melee_modes::tu::script_game as sg;
    // SAFETY: the script API's read-only accessors over the running match's fighters (null-checked inside)
    unsafe {
        if sg::ScriptGame_FighterI(slot, 0) != 1 {
            return None;
        }
        let mut hits = [None; 4];
        for (i, h) in hits.iter_mut().enumerate() {
            if sg::ScriptGame_HitI(slot, i as i32, 0) > 0 {
                *h = Some((sg::ScriptGame_HitF(slot, i as i32, 2), sg::ScriptGame_HitF(slot, i as i32, 3), sg::ScriptGame_HitF(slot, i as i32, 1)));
            }
        }
        Some(Fighter {
            x: sg::ScriptGame_FighterF(slot, 0),
            y: sg::ScriptGame_FighterF(slot, 1),
            vx: sg::ScriptGame_FighterF(slot, 2),
            vy: sg::ScriptGame_FighterF(slot, 3),
            facing: sg::ScriptGame_FighterF(slot, 5),
            hitlag: sg::ScriptGame_FighterF(slot, 7),
            percent: sg::ScriptGame_FighterF(slot, 4),
            kind: sg::ScriptGame_FighterI(slot, 1),
            action: sg::ScriptGame_FighterI(slot, 3),
            air: sg::ScriptGame_FighterI(slot, 4) == 1,
            stocks: sg::ScriptGame_FighterI(slot, 5),
            falls: sg::ScriptGame_FighterI(slot, 8),
            jumps_used: sg::ScriptGame_LabI(slot, 6),
            max_jumps: sg::ScriptGame_LabI(slot, 7),
            hitstun: sg::ScriptGame_LabI(slot, 10) == 1,
            iasa: sg::ScriptGame_LabI(slot, 11) == 1,
            hits,
        })
    }
}

/// The view of the running match for `bot` (nothing when no match runs).
pub fn read_view(bot: &Bot) -> View {
    let me = fighter(bot.slot);
    let opp = me.and(fighter(bot.opp));
    // SAFETY: a read of stage_info.grkind
    let grkind = if me.is_some() { unsafe { melee_modes::tu::script_game::ScriptGame_StageKind() } } else { 0 };
    View { me, opp, grkind }
}

/// `MELEE_PAD_BOT_TRACE=N`: one line every N reads (the bot's view and pad; diagnostics for the no-SD runs).
fn trace(bot: &Bot, v: &View, p: &Pad, tag: &str) {
    static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let n = *EVERY.get_or_init(|| std::env::var("MELEE_PAD_BOT_TRACE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    let Some(me) = v.me.filter(|_| n > 0 && bot.c.reads % n == 0) else { return };
    eprintln!(
        "melee: {tag}: pad bot P{} trace {}: x {:.1} y {:.1} vy {:.2} act {} air {} jumps {}/{} stun {} | opp x {:.1} y {:.1} act {} {:.0}% | pad {:#06x} {} {} tr {}",
        bot.slot + 1,
        bot.c.reads,
        me.x,
        me.y,
        me.vy,
        me.action,
        me.air as u8,
        me.jumps_used,
        me.max_jumps,
        me.hitstun as u8,
        v.opp.map_or(0.0, |o| o.x),
        v.opp.map_or(0.0, |o| o.y),
        v.opp.map_or(-1, |o| o.action),
        v.opp.map_or(0.0, |o| o.percent),
        p.buttons,
        p.sx,
        p.sy,
        p.tr
    );
}

fn log_note(bot: &mut Bot, tag: &str) {
    let Some(n) = bot.take_note() else { return };
    let c = bot.c;
    match n {
        Note::LostStock { falls, sd, x, y, action, read } => eprintln!(
            "melee: {tag}: pad bot P{}: lost a stock ({}; fall {falls}) at read {read}, x {x:.1} y {y:.1} action {action}",
            bot.slot + 1,
            if sd { "SD" } else { "hit" }
        ),
        Note::Counters => eprintln!(
            "melee: {tag}: pad bot P{}: reads {} plans {} steps {} shields {} jumps {} up-Bs {} ledges {} excursions {} stocks lost {} (SD {}) opponent stocks lost {}",
            bot.slot + 1,
            c.reads,
            c.plans,
            c.steps,
            c.shields,
            c.jumps,
            c.up_bs,
            c.ledges,
            c.excursions,
            c.lost,
            c.sds,
            c.opp_lost
        ),
    }
}

/// A netplay match's bot feed: one pad per session frame, decided the first time that frame is asked for (the frame
/// loop, or the session's live sample on a catch-up tick) and the same pad after (a small ring; no heap).
pub struct Feed {
    pub bot: Bot,
    ring: [(i32, Pad); 32],
    tag: &'static str,
}

impl Feed {
    pub fn new(bot: Bot, tag: &'static str) -> Feed {
        Feed { bot, ring: [(i32::MIN, Pad::default()); 32], tag }
    }
    /// The pad for session frame `ff` (neutral outside a match).
    pub fn pad(&mut self, ff: i32) -> RbInput {
        let k = ff.rem_euclid(32) as usize;
        if self.ring[k].0 == ff {
            return self.ring[k].1.input();
        }
        let v = read_view(&self.bot);
        let p = self.bot.step(&v).unwrap_or_default();
        trace(&self.bot, &v, &p, self.tag);
        log_note(&mut self.bot, self.tag);
        self.ring[k] = (ff, p);
        p.input()
    }
}

/// The offline bots (`MELEE_PAD_BOT`), applied after the pad script on every PADRead.
pub struct Offline {
    bots: [Option<(Bot, usize)>; 4],
}

impl Offline {
    /// From `MELEE_PAD_BOT` (`slot,channel,seed[;...]`), if set and allowed (`headless`: a `--headless` run counts as a
    /// test run).
    pub fn from_env(headless: bool) -> Option<Offline> {
        let v = std::env::var(OFFLINE_ENV).ok().filter(|v| !v.trim().is_empty())?;
        if let Err(e) = allowed(headless || crate::agent_direct::agent_run(), false, 0) {
            eprintln!("melee: {e}");
            return None;
        }
        let mut o = Offline::parse(&v, edge_env());
        for (b, _) in o.bots.iter_mut().flatten() {
            b.excursion = excursion_env();
        }
        if o.bots.iter().all(Option::is_none) {
            eprintln!("melee: {OFFLINE_ENV}: expected <slot>,<channel>,<seed>[;...]");
            return None;
        }
        for (b, ch) in o.bots.iter().flatten() {
            eprintln!("melee: pad bot: slot {} on channel {ch} against slot {}, excursions {:?} (TEST-ONLY)", b.slot, b.opp, b.excursion);
        }
        Some(o)
    }
    pub fn parse(v: &str, edge: Option<f32>) -> Offline {
        let mut bots: [Option<(Bot, usize)>; 4] = [None, None, None, None];
        let mut n = 0;
        for part in v.split(';') {
            let f: Vec<&str> = part.split(',').map(str::trim).collect();
            let (Some(slot), Some(ch)) = (f.first().and_then(|s| s.parse::<i32>().ok()), f.get(1).and_then(|s| s.parse::<usize>().ok())) else { continue };
            let seed = f.get(2).and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
            if (0..6).contains(&slot) && ch < 4 && n < 4 {
                bots[n] = Some((Bot::new(slot, if slot == 0 { 1 } else { 0 }, seed, edge), ch));
                n += 1;
            }
        }
        Offline { bots }
    }
    /// Drive the bots' channels (in a match only). Returns the channels driven.
    pub fn apply(&mut self, st: &mut [melee_types::PADStatus; 4]) -> u32 {
        let mut driven = 0;
        // never online: a Slippi match takes the bot only through its own gated path (MELEE_SLIPPI_NP_PADGEN); a native
        // netplay run gets no offline bot at all (retail_flow attach_pad_bot)
        if melee_core::slippi_online::is_on() {
            return 0;
        }
        for (b, ch) in self.bots.iter_mut().flatten() {
            let v = read_view(b);
            if let Some(p) = b.step(&v) {
                trace(b, &v, &p, "offline");
                p.write(&mut st[*ch]);
                driven |= 1 << *ch;
            }
            log_note(b, "offline");
        }
        driven
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(x: f32, y: f32) -> Fighter {
        Fighter { x, y, facing: 1.0, kind: FT_FOX, action: AS_WAIT, max_jumps: 2, jumps_used: 0, falls: 0, stocks: 4, ..Fighter::default() }
    }
    fn view(me: Fighter, opp: Fighter, gr: i32) -> View {
        View { me: Some(me), opp: Some(opp), grkind: gr }
    }
    const LEGAL: [i32; 6] = [GR_BATTLE, GR_LAST, GR_OLDPUPUPU, GR_STORY, GR_IZUMI, GR_PSTADIUM];

    #[test]
    fn padgen_values() {
        assert_eq!(parse_padgen("7"), Some(PadGen::Seed(7)));
        assert_eq!(parse_padgen("bot"), Some(PadGen::Bot(1)));
        assert_eq!(parse_padgen(" bot:5 "), Some(PadGen::Bot(5)));
        assert_eq!(parse_padgen("bot,9"), Some(PadGen::Bot(9)));
        assert_eq!(parse_padgen("bot:x"), None);
        assert_eq!(parse_padgen("off"), None);
    }

    #[test]
    fn gating() {
        use melee_modes::tu::slippi_online::{MODE_DIRECT, MODE_RANKED, MODE_UNRANKED};
        assert!(allowed(false, false, MODE_DIRECT).is_err(), "a player's run never gets the bot");
        assert!(allowed(true, false, MODE_UNRANKED).is_ok(), "a mock / loopback queue is a test");
        assert!(allowed(true, true, MODE_DIRECT).is_ok(), "the agent's real Direct (opponent.sh)");
        assert!(allowed(true, true, MODE_UNRANKED).is_err());
        assert!(allowed(true, true, MODE_RANKED).is_err());
    }

    #[test]
    fn legal_stages_have_their_own_edges() {
        let mut seen = Vec::new();
        for g in LEGAL {
            let s = stage_of(g, None);
            assert!(s.edge > 50.0 && s.edge < 90.0, "{g}");
            assert!(!seen.contains(&s.edge.to_bits()), "{g} shares an edge");
            seen.push(s.edge.to_bits());
        }
        assert_eq!(stage_of(GR_BATTLE, Some(60.0)).edge, 60.0);
    }

    #[test]
    fn outside_a_match_it_leaves_the_pad() {
        let mut b = Bot::new(0, 1, 1, None);
        assert_eq!(b.step(&View::default()), None);
        assert_eq!(b.step(&View { me: Some(f(0.0, 0.0)), opp: None, grkind: GR_BATTLE }), None);
    }

    #[test]
    fn off_stage_with_a_jump_jumps_toward_the_stage() {
        for g in LEGAL {
            let s = stage_of(g, None);
            for side in [1.0f32, -1.0] {
                let mut b = Bot::new(0, 1, 3, None);
                let me = Fighter { air: true, vy: -1.0, jumps_used: 1, ..f(side * (s.edge + 20.0), s.ground - 10.0) };
                let p = b.step(&view(me, f(0.0, 0.0), g)).unwrap();
                assert_eq!(p.buttons, BTN_X, "{g}");
                assert_eq!(p.sx as f32 * side, -100.0, "{g}: toward the stage");
                assert!(p.sy >= 0, "never fast-falls off stage");
            }
        }
    }

    #[test]
    fn fox_up_b_aims_at_the_ledge_without_jumps() {
        let s = stage_of(GR_BATTLE, None);
        let mut b = Bot::new(0, 1, 3, None);
        let me = Fighter { air: true, vy: -2.0, jumps_used: 2, ..f(s.edge + 30.0, s.ground - 30.0) };
        let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert_eq!(p.buttons, BTN_B);
        assert!(p.sy >= 80, "pressed as an up-B: {p:?}");
        // then it holds the aim through the charge
        let me2 = Fighter { action: 360, ..me };
        let p2 = b.step(&view(me2, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert_eq!(p2.buttons, 0);
        assert!(p2.sx < 0 && p2.sy > 0);
    }

    #[test]
    fn under_the_stage_it_aims_out_and_up() {
        let s = stage_of(GR_LAST, None);
        let mut b = Bot::new(0, 1, 3, None);
        let me = Fighter { air: true, vy: -2.0, jumps_used: 2, ..f(s.edge - 10.0, s.ground - 30.0) };
        let p = b.step(&view(me, f(0.0, 0.0), GR_LAST)).unwrap();
        assert_eq!(p.buttons, BTN_B);
        let p = b.step(&view(Fighter { action: 360, ..me }, f(0.0, 0.0), GR_LAST)).unwrap();
        assert!(p.sx > 0 && p.sy > 0, "aimed out and up: {p:?}");
    }

    #[test]
    fn jigglypuff_never_up_bs_and_keeps_jumping() {
        let s = stage_of(GR_BATTLE, None);
        let mut b = Bot::new(0, 1, 3, None);
        let mut jumps = 0;
        for i in 0..200 {
            let me = Fighter { kind: FT_PURIN, air: true, vy: -1.0, jumps_used: 1 + jumps.min(5), max_jumps: 6, ..f(s.edge + 25.0, s.ground - 5.0 - i as f32 * 0.1) };
            let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
            assert_eq!(p.buttons & BTN_B, 0);
            if p.buttons & BTN_X != 0 {
                jumps += 1;
            }
        }
        assert!(jumps >= 5, "{jumps}");
    }

    #[test]
    fn the_generic_up_b_goes_up_and_in() {
        let s = stage_of(GR_STORY, None);
        let mut b = Bot::new(0, 1, 3, None);
        let me = Fighter { kind: FT_MARIO, air: true, vy: -2.0, jumps_used: 2, ..f(-(s.edge + 10.0), s.ground - 2.0) };
        let p = b.step(&view(me, f(0.0, 0.0), GR_STORY)).unwrap();
        assert_eq!(p.buttons, BTN_B);
        assert!(p.sx > 0 && p.sy >= 80);
    }

    #[test]
    fn on_the_ledge_it_climbs() {
        let s = stage_of(GR_BATTLE, None);
        let mut b = Bot::new(0, 1, 3, None);
        let mut toward = 0;
        for _ in 0..40 {
            let me = Fighter { action: 253, ..f(s.edge + 1.0, s.ground - 10.0) };
            let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
            assert!(p.sx <= 0, "never away from the stage");
            assert!(p.sy >= 0, "never drops");
            if p.sx < 0 {
                toward += 1;
            }
        }
        assert!(toward > 20);
    }

    #[test]
    fn it_shields_an_attack_in_range() {
        let mut b = Bot::new(0, 1, 3, None);
        let mut op = f(10.0, 0.0);
        op.hits[0] = Some((5.0, 8.0, 4.0));
        op.action = 50;
        let p = b.step(&view(f(0.0, 0.0), op, GR_BATTLE)).unwrap();
        assert_eq!(p.buttons, BTN_R);
        assert_eq!(p.tr, 255);
        assert_eq!(b.c.shields, 1);
        // a hitbox far away: no shield
        let mut b = Bot::new(0, 1, 3, None);
        let mut op = f(60.0, 0.0);
        op.hits[0] = Some((55.0, 8.0, 4.0));
        let p = b.step(&view(f(0.0, 0.0), op, GR_BATTLE)).unwrap();
        assert_ne!(p.buttons, BTN_R);
    }

    #[test]
    fn it_approaches_and_attacks() {
        let mut b = Bot::new(0, 1, 3, None);
        let p = b.step(&view(f(-40.0, 0.0), f(20.0, 0.0), GR_LAST)).unwrap();
        assert!(p.sx > 0 && p.buttons == 0, "moves in: {p:?}");
        let mut pressed = false;
        for _ in 0..50 {
            let p = b.step(&view(f(0.0, 0.0), f(8.0, 0.0), GR_LAST)).unwrap();
            pressed |= p.buttons & (BTN_A | BTN_B | BTN_X) != 0;
        }
        assert!(pressed && b.c.plans > 0);
    }

    #[test]
    fn it_never_walks_past_its_edge_on_the_ground() {
        for g in LEGAL {
            let s = stage_of(g, None);
            for side in [1.0f32, -1.0] {
                let mut b = Bot::new(0, 1, 11, None);
                for i in 0..400 {
                    let me = Fighter { facing: side, ..f(side * (s.edge - EDGE_MARGIN + 0.5), s.ground) };
                    // the opponent hangs past the edge, or stands just inside it
                    let opx = side * if i % 2 == 0 { s.edge + 5.0 } else { s.edge - 3.0 };
                    let op = Fighter { air: i % 2 == 0, ..f(opx, s.ground) };
                    let p = b.step(&view(me, op, g)).unwrap();
                    let outward = p.sx as f32 * side;
                    // a move's stick (a tilt / smash toward the facing, with A) is not movement
                    if p.buttons & (BTN_A | BTN_B) == 0 {
                        assert!(outward <= 0.0, "{g} side {side} read {i}: {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn same_seed_same_pads() {
        let run = |seed| {
            let mut b = Bot::new(0, 1, seed, None);
            let mut out = Vec::new();
            for i in 0..2000 {
                let x = ((i as f32) * 0.05).sin() * 50.0;
                let me = Fighter { action: if i % 7 == 0 { AS_WAIT } else { 50 }, iasa: i % 5 == 0, ..f(x, 0.0) };
                out.push(b.step(&view(me, f(x + 10.0, 0.0), GR_BATTLE)).unwrap());
            }
            out
        };
        assert_eq!(run(5), run(5));
        assert_ne!(run(5), run(6));
    }

    #[test]
    fn it_counts_an_sd() {
        let mut b = Bot::new(0, 1, 1, None);
        b.step(&view(f(0.0, 0.0), f(10.0, 0.0), GR_BATTLE));
        for _ in 0..400 {
            b.step(&view(f(0.0, 0.0), f(10.0, 0.0), GR_BATTLE));
        }
        let me = Fighter { falls: 1, action: 0, ..f(0.0, -200.0) };
        b.step(&view(me, f(10.0, 0.0), GR_BATTLE));
        assert_eq!((b.c.lost, b.c.sds), (1, 1));
        assert!(matches!(b.take_note(), Some(Note::LostStock { sd: true, .. })));
    }

    #[test]
    fn an_excursion_runs_off_then_recovers() {
        let s = stage_of(GR_BATTLE, None);
        let mut b = Bot::new(0, 1, 1, None);
        b.excursion = Some(10);
        let mut p = Pad::default();
        b.c.excursions = 1;
        for _ in 0..10 {
            p = b.step(&view(f(40.0, 0.0), f(0.0, 0.0), GR_BATTLE)).unwrap();
        }
        assert_eq!(p.sx, 100, "toward the near edge");
        // off the stage (the second excursion burns the double jump outward once under the ledge's height), then back
        let me = Fighter { air: true, vy: -1.0, jumps_used: 1, ..f(s.edge + 5.0, s.ground - 1.0) };
        let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert_eq!((p.buttons, p.sx), (0, 100), "drifting out: {p:?}");
        let me = Fighter { y: s.ground - 20.0, ..me };
        let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert_eq!((p.buttons, p.sx), (BTN_X, 100), "{p:?}");
        let me = Fighter { jumps_used: 2, ..me };
        let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert!(p.buttons == BTN_B && p.sy > 0 && p.sx <= 0, "then the up-B: {p:?}");
    }

    #[test]
    fn under_the_stage_it_drifts_out_first() {
        let s = stage_of(GR_OLDPUPUPU, None);
        let mut b = Bot::new(0, 1, 3, None);
        let me = Fighter { kind: FT_MARIO, air: true, vy: 1.0, jumps_used: 2, ..f(s.edge - 8.0, s.ground - 40.0) };
        let p = b.step(&view(me, f(0.0, 0.0), GR_OLDPUPUPU)).unwrap();
        assert!(p.sx > 0, "out from under: {p:?}");
        let me = Fighter { x: s.edge + 10.0, y: s.ground - 2.0, ..me };
        let p = b.step(&view(me, f(0.0, 0.0), GR_OLDPUPUPU)).unwrap();
        assert!(p.sx < 0, "then in: {p:?}");
    }

    #[test]
    fn above_the_ledge_the_aim_is_onto_the_stage() {
        let s = stage_of(GR_BATTLE, None);
        let mut b = Bot::new(0, 1, 3, None);
        // high and close: no up-B yet (it drifts in)
        let me = Fighter { air: true, vy: -1.0, jumps_used: 2, ..f(-(s.edge + 4.0), s.ground + 40.0) };
        let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert_eq!(p.buttons & BTN_B, 0);
        assert!(p.sx > 0);
        // high and far, the inside target out of reach (87 > 70): still drifting
        let me = Fighter { x: -(s.edge + 60.0), ..me };
        assert_eq!(b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap().buttons & BTN_B, 0);
        // far out and above the stage with the target in reach (62): the up-B, aimed down into the stage
        let me = Fighter { x: -(s.edge + 40.0), y: s.ground + 20.0, ..me };
        assert_eq!(b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap().buttons, BTN_B);
        let p = b.step(&view(Fighter { action: 360, ..me }, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert!(p.sx > 0 && p.sy < 0, "{p:?}");
        let dx = -(s.edge - 20.0) - me.x;
        assert!((p.sx as f32 / p.sy as f32 - dx / (s.ground + 5.0 - me.y)).abs() < 0.1);
    }

    #[test]
    fn high_and_out_it_waits_until_the_target_is_in_reach() {
        let s = stage_of(GR_BATTLE, None);
        // Falco 41 out and 60 up: the onto-the-stage target is 82 away (reach 50): no up-B yet
        let mut b = Bot::new(0, 1, 3, None);
        let me = Fighter { kind: FT_FALCO, air: true, vy: -1.0, jumps_used: 2, ..f(s.edge + 41.0, s.ground + 60.0) };
        let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert_eq!(p.buttons & BTN_B, 0, "{p:?}");
        assert!(p.sx < 0);
        // Pikachu 28 out at any height: not while the target is out of reach
        let mut b = Bot::new(0, 1, 3, None);
        let me = Fighter { kind: FT_PIKACHU, air: true, vy: -1.0, jumps_used: 2, ..f(-(s.edge + 28.0), s.ground + 50.0) };
        assert_eq!(b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap().buttons & BTN_B, 0);
        // falling to the ledge's height: it goes
        let me = Fighter { y: s.ground + 2.0, ..me };
        assert_eq!(b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap().buttons, BTN_B);
    }

    #[test]
    fn the_aim_is_latched_through_the_charge() {
        let s = stage_of(GR_BATTLE, None);
        let mut b = Bot::new(0, 1, 3, None);
        let me = Fighter { air: true, vy: -1.0, jumps_used: 2, ..f(s.edge + 30.0, s.ground + 4.0) };
        assert_eq!(b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap().buttons, BTN_B);
        // the charge lifts it over ground + 5: the target stays the ledge's (in and up), not the inside one (in and down)
        let me = Fighter { action: 360, y: s.ground + 7.0, ..me };
        let p = b.step(&view(me, f(0.0, 0.0), GR_BATTLE)).unwrap();
        assert!(p.sx < 0 && p.sy > 0, "{p:?}");
    }

    #[test]
    fn a_stall_on_a_centred_platform_drops_through() {
        let s = stage_of(GR_STORY, None);
        let mut b = Bot::new(0, 1, 3, None);
        // the opponent past the ledge's x on the main stage's level (out of reach) and the bot on the top platform
        let op = Fighter { air: true, ..f(s.edge + 20.0, s.ground) };
        let mut down = false;
        for _ in 0..400 {
            let p = b.step(&view(f(2.0, 42.0), op, GR_STORY)).unwrap();
            down |= p.sy <= -80;
        }
        assert!(down, "it never dropped");
    }

    #[test]
    fn walking_into_a_platform_edge_drops_through() {
        let mut b = Bot::new(0, 1, 3, None);
        // on Battlefield's right platform's inner end, the opponent on the left one
        let me = Fighter { action: 246, ..f(20.0, 27.2) };
        let op = f(-23.3, 27.2);
        let mut down = false;
        for _ in 0..200 {
            down |= b.step(&view(me, op, GR_BATTLE)).unwrap().sy <= -80;
        }
        assert!(down, "it kept walking into the edge");
    }

    #[test]
    fn offline_spec() {
        let o = Offline::parse("0,0,7;1,1", None);
        let v: Vec<_> = o.bots.iter().flatten().map(|(b, c)| (b.slot, b.opp, *c)).collect();
        assert_eq!(v, vec![(0, 1, 0), (1, 0, 1)]);
        assert!(Offline::parse("x", None).bots.iter().all(Option::is_none));
    }
}
