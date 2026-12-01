//! Experimental live coach (private build, render-only, off by default): punish callouts and danger warnings
//! drawn next to the eval bar.
//!
//! - **Punish callout**: when the local player opens the opponent up (a conversion starts, slippi-js style:
//!   neutral win / counter hit / trade), a short line for ~1.5 s with the database's kill rate and average
//!   damage for that attacker x victim x opening x victim-percent cell (cells with n < 200 are skipped).
//! - **Danger warning**: once per stock, when the local player's percent crosses the 25th-percentile kill
//!   percent for this matchup (attacker = opponent), plus how often they died early this session.
//!
//! Enablement & safety (same contract as `evalbar`): `MELEE_LIVECOACH=1`, `livecoach=1` in settings.cfg,
//! `--livecoach`, or Settings -> OVERLAYS "Live coach". Never in ranked (`evalbar::is_ranked_now`). Harness-owned,
//! strictly read-only on game state, never touches RNG, rollback snapshots or goldens; no per-frame heap
//! allocation. The table is a local file (`MELEE_LIVECOACH_DATA` or `%APPDATA%\gdmelee\livecoach.bin`, written by
//! `E:\Projects\coach\export_livecoach.py`); never bundled in the repository.
//!
//! The local player: `MELEE_LIVECOACH_PORT=1..4`, else `MELEE_LOBBY_STATUS_PORT`, else port 1 (falls back to the
//! first active fighter when that port is not playing).

use std::path::{Path, PathBuf};
use std::time::Instant;

use melee_platform::overlay::{CoachLineView, COACH_LINE_MAX};

pub const MAGIC: &[u8; 8] = b"GMLCOACH";
pub const VERSION: u32 = 1;
pub const NCH: usize = 39;
pub const NOP: usize = 3;
pub const NB: usize = 8;
/// Minimum sample count for a conversion cell or a matchup's kill-percent quantiles.
pub const MIN_N: u32 = 200;
/// Frames a callout stays up.
pub const CALLOUT_FRAMES: u32 = 90;
/// Frames a danger warning stays up (not pre-empted by callouts meanwhile).
pub const DANGER_FRAMES: u32 = 150;
/// slippi-js: a conversion ends 45 frames after the victim left hitstun/grab/tech (grounded or not in disadvantage).
pub const RESET_FRAMES: u32 = 45;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConvCell {
    pub n: u32,
    pub kills: u32,
    pub avg_dmg: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KillCell {
    pub n: u32,
    pub p25: f32,
    pub p50: f32,
    pub p75: f32,
}

/// The conversion + kill-percent table (GMLCOACH v1, see export_livecoach.py).
pub struct CoachTable {
    conv: Vec<ConvCell>,
    kill: Vec<KillCell>,
}

impl CoachTable {
    pub fn load(path: &Path) -> Result<Self, String> {
        let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_bytes(&b)
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self, String> {
        if b.len() < 24 || &b[..8] != MAGIC {
            return Err("not a GMLCOACH file".into());
        }
        let u = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        if u(8) != VERSION || u(12) as usize != NCH || u(16) as usize != NOP || u(20) as usize != NB {
            return Err(format!("unsupported GMLCOACH header (v{}, {}x{}x{})", u(8), u(12), u(16), u(20)));
        }
        let nconv = NCH * NCH * NOP * NB;
        let nkill = (NCH + 1) * NCH;
        let need = 24 + nconv * 12 + nkill * 16;
        if b.len() != need {
            return Err(format!("GMLCOACH size {} != {need}", b.len()));
        }
        let mut o = 24;
        let mut conv = Vec::with_capacity(nconv);
        for _ in 0..nconv {
            conv.push(ConvCell { n: u(o), kills: u(o + 4), avg_dmg: f(o + 8) });
            o += 12;
        }
        let mut kill = Vec::with_capacity(nkill);
        for _ in 0..nkill {
            kill.push(KillCell { n: u(o), p25: f(o + 4), p50: f(o + 8), p75: f(o + 12) });
            o += 16;
        }
        Ok(Self { conv, kill })
    }

    /// The cell for `attacker` opening `victim` with `open` at the victim's start percent, if n >= MIN_N.
    pub fn conversion(&self, attacker: usize, victim: usize, open: Opening, start_pct: f32) -> Option<ConvCell> {
        if attacker >= NCH || victim >= NCH {
            return None;
        }
        let c = self.conv[((attacker * NCH + victim) * NOP + open as usize) * NB + pct_bucket(start_pct)];
        (c.n >= MIN_N).then_some(c)
    }

    /// Kill-percent quantiles for `victim` killed by `attacker` (falls back to any attacker), if n >= MIN_N.
    pub fn kill_pcts(&self, attacker: usize, victim: usize) -> Option<KillCell> {
        if victim >= NCH {
            return None;
        }
        if attacker < NCH {
            let c = self.kill[(attacker + 1) * NCH + victim];
            if c.n >= MIN_N {
                return Some(c);
            }
        }
        let c = self.kill[victim];
        (c.n >= MIN_N).then_some(c)
    }

    #[cfg(test)]
    fn empty() -> Self {
        Self { conv: vec![ConvCell::default(); NCH * NCH * NOP * NB], kill: vec![KillCell::default(); (NCH + 1) * NCH] }
    }
}

pub fn pct_bucket(p: f32) -> usize {
    if !p.is_finite() || p < 0.0 {
        return 0;
    }
    ((p / 20.0) as usize).min(NB - 1)
}

/// Early-death threshold like coach's `early_death_threshold` (80% for a 115% median midweight), to 5%.
pub fn early_death_pct(k: &KillCell) -> f32 {
    let t = (80.0 * (k.p50 / 115.0)).clamp(55.0, 100.0);
    (t / 5.0).round() * 5.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    NeutralWin = 0,
    CounterHit = 1,
    Trade = 2,
}

impl Opening {
    pub fn label(self) -> &'static str {
        match self {
            Opening::NeutralWin => "Neutral win",
            Opening::CounterHit => "Counter hit",
            Opening::Trade => "Trade",
        }
    }
}

// Action-state classes, as in coach/conv_bench.py (slippi-js isInHitstun / isGrabbed / isDown / isDead).
pub(crate) fn is_dead(a: i32) -> bool {
    (0..=10).contains(&a)
}
pub(crate) fn is_disadv(a: i32) -> bool {
    (75..=91).contains(&a) || a == 38 || (223..=232).contains(&a) || ((266..=304).contains(&a) && a != 293)
}
fn is_down_tech(a: i32) -> bool {
    (183..=204).contains(&a)
}

/// One fighter's per-frame inputs to the detector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pl {
    pub action: i32,
    pub percent: f32,
    pub stocks: i32,
    pub airborne: bool,
    /// Position x and facing (+1 right / -1 left): habit classifiers only (toward / away).
    pub x: f32,
    pub facing: f32,
}

#[derive(Clone, Copy, Debug)]
struct Conv {
    /// Frames since the victim was last in hitstun / grabbed / teching (counts once grounded).
    reset: u32,
}

/// Live conversion tracker for a 1v1 (index 0/1 = the two active fighters), slippi-js semantics at 1-frame stride.
#[derive(Default)]
pub struct Detector {
    prev: Option<[Pl; 2]>,
    /// Active conversion where fighter `i` is the attacker.
    act: [Option<Conv>; 2],
}

/// An opening this frame: the attacker index, its kind and the victim's percent before the hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenEvent {
    pub attacker: usize,
    pub kind: Opening,
    pub start_pct: f32,
}

impl Detector {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Some conversion (either side) is in progress.
    pub fn in_conv(&self) -> bool {
        self.act.iter().any(|a| a.is_some())
    }

    pub(crate) fn is_active(&self, attacker: usize) -> bool {
        self.act.get(attacker).is_some_and(|a| a.is_some())
    }

    /// Feed one frame; returns the openings that started on it (at most one per attacker).
    pub fn step(&mut self, cur: [Pl; 2]) -> [Option<OpenEvent>; 2] {
        let Some(prev) = self.prev.replace(cur) else { return [None, None] };
        let mut opened = [None::<f32>; 2];
        for a in 0..2 {
            let v = 1 - a;
            let (pv, cv) = (prev[v], cur[v]);
            if cv.stocks < pv.stocks {
                self.act[a] = None;
                continue;
            }
            let dp = cv.percent - pv.percent;
            let dis = is_disadv(cv.action);
            let hit = dp > 0.2 && !is_dead(cv.action) && (dis || dp >= 2.0);
            match self.act[a].as_mut() {
                None => {
                    if dis || hit {
                        self.act[a] = Some(Conv { reset: 0 });
                        opened[a] = Some(pv.percent);
                    }
                }
                Some(c) => {
                    if dis || is_down_tech(cv.action) || hit {
                        c.reset = 0;
                    } else {
                        if c.reset > 0 || !cv.airborne {
                            c.reset += 1;
                        }
                        if c.reset > RESET_FRAMES {
                            self.act[a] = None;
                        }
                    }
                }
            }
        }
        let mut out = [None, None];
        for a in 0..2 {
            if let Some(sp) = opened[a] {
                let kind = if opened[1 - a].is_some() {
                    Opening::Trade
                } else if self.act[1 - a].is_some() {
                    Opening::CounterHit
                } else {
                    Opening::NeutralWin
                };
                out[a] = Some(OpenEvent { attacker: a, kind, start_pct: sp });
            }
        }
        out
    }
}

pub fn char_name(id: i32) -> &'static str {
    const N: [&str; 27] = [
        "Mario", "Fox", "Falcon", "DK", "Kirby", "Bowser", "Link", "Sheik", "Ness", "Peach", "ICs", "Nana",
        "Pikachu", "Samus", "Yoshi", "Puff", "Mewtwo", "Luigi", "Marth", "Zelda", "Young Link", "Doc", "Falco",
        "Pichu", "G&W", "Ganon", "Roy",
    ];
    N.get(id as usize).copied().unwrap_or("CPU")
}

/// Fixed-capacity line writer (no heap).
struct LineBuf {
    b: [u8; COACH_LINE_MAX],
    len: usize,
}
impl core::fmt::Write for LineBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.len < COACH_LINE_MAX {
                self.b[self.len] = if c.is_ascii() { c } else { b'?' };
                self.len += 1;
            }
        }
        Ok(())
    }
}

pub const CALLOUT_COLOR: [u8; 4] = [235, 238, 245, 255];
pub const DANGER_COLOR: [u8; 4] = [250, 120, 90, 255];
pub const HABIT_COLOR: [u8; 4] = [140, 210, 255, 255];
/// How long a habit read stays up (frames).
pub const HABIT_FRAMES: u32 = 60;
/// Line priorities: kill-range warning > habit read > punish callout.
const PRIO_CALLOUT: u8 = 0;
const PRIO_HABIT: u8 = 1;
const PRIO_DANGER: u8 = 2;

/// `Tech: away 4/6`
pub fn habit_line(s: crate::livecoach_habits::Sit, opt: usize, k: u32, n: u32) -> CoachLineView {
    use core::fmt::Write;
    make_line(HABIT_COLOR, 0, |w| {
        let _ = write!(w, "{}: {} {}/{}", s.name(), s.opt(opt), k, n);
    })
    .0
}

fn make_line(color: [u8; 4], frames: u32, f: impl FnOnce(&mut LineBuf)) -> (CoachLineView, u32) {
    let mut lb = LineBuf { b: [0; COACH_LINE_MAX], len: 0 };
    f(&mut lb);
    (CoachLineView { text: lb.b, len: lb.len as u8, color }, frames)
}

pub fn callout_line(ev: &OpenEvent, opp_char: i32, c: &ConvCell) -> CoachLineView {
    use core::fmt::Write;
    let kill = if c.n > 0 { 100.0 * c.kills as f32 / c.n as f32 } else { 0.0 };
    make_line(CALLOUT_COLOR, 0, |w| {
        let _ = write!(
            w,
            "{} @ {:.0}% vs {} - kill {:.0}% | avg {:.0}%",
            ev.kind.label(),
            ev.start_pct.max(0.0),
            char_name(opp_char),
            kill,
            c.avg_dmg
        );
    })
    .0
}

pub fn danger_line(opp_char: i32, k: &KillCell, early: Option<(f32, u16)>) -> CoachLineView {
    use core::fmt::Write;
    make_line(DANGER_COLOR, 0, |w| {
        let _ = write!(w, "Kill range vs {} (>= {:.0}%)", char_name(opp_char), k.p25);
        if let Some((t, n)) = early {
            let _ = write!(w, " | died below {t:.0}% x{n} this session");
        }
    })
    .0
}

pub fn default_data_path() -> PathBuf {
    if let Ok(p) = std::env::var("MELEE_LIVECOACH_DATA") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Some(p) = crate::cfg::text("livecoach_data") {
        return PathBuf::from(p);
    }
    if let Ok(app) = std::env::var("APPDATA") {
        return PathBuf::from(app).join("gdmelee").join("livecoach.bin");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("gdmelee").join("livecoach.bin");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("gdmelee").join("livecoach.bin");
    }
    PathBuf::from("livecoach.bin")
}

pub(crate) fn local_port_pref() -> i32 {
    for k in ["MELEE_LIVECOACH_PORT", "MELEE_LOBBY_STATUS_PORT"] {
        if let Some(p) = std::env::var(k).ok().and_then(|v| v.trim().parse::<i32>().ok()).filter(|p| (1..=4).contains(p)) {
            return p - 1;
        }
    }
    0
}

/// Strictly read-only snapshot of the two active fighters: (port, char, Pl) each; None unless exactly two.
fn capture() -> Option<[(i32, i32, Pl); 2]> {
    // SAFETY: read-only access to the engine's VS scene controller and active fighter entities (as evalbar).
    unsafe {
        let ctrl = &*core::ptr::addr_of!(melee_runtime::tu::gmvs_state::controller);
        if ctrl.start.is_teams != 0 {
            return None;
        }
        let mut out = [(0i32, 0i32, Pl::default()); 2];
        let mut n = 0usize;
        for port in 0..4i32 {
            let g = melee_fighter::player::get_entity(port);
            if g.is_null() || (*g).user_data.is_null() {
                continue;
            }
            if n >= 2 {
                return None;
            }
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            out[n] = (
                port,
                fp.kind as i32,
                Pl {
                    action: fp.motion_id as i32,
                    percent: fp.dmg.x1830_percent,
                    stocks: melee_fighter::stale::stocks(port),
                    airborne: fp.ground_or_air != melee_types::GA_Ground,
                    x: fp.cur_pos.x,
                    facing: fp.facing_dir,
                },
            );
            n += 1;
        }
        (n == 2).then_some(out)
    }
}

/// Session-and-match state of the coach given one frame of two fighters (pure; unit-tested).
pub struct Brain {
    det: Detector,
    ports: Option<(i32, i32)>,
    /// Danger warning already shown on this stock count of the local player.
    danger_stock: i32,
    prev_local: Option<Pl>,
    /// Session early-death counts, [opponent char][local char].
    early: [[u16; NCH]; NCH],
    line: Option<(CoachLineView, u32, u8)>,
    habit: crate::livecoach_habits::Tracker,
}

impl Default for Brain {
    fn default() -> Self {
        Self { det: Detector::default(), ports: None, danger_stock: -1, prev_local: None, early: [[0; NCH]; NCH], line: None, habit: Default::default() }
    }
}

impl Brain {
    pub fn end_match(&mut self) {
        self.det.reset();
        self.ports = None;
        self.danger_stock = -1;
        self.prev_local = None;
        self.line = None;
        self.habit.reset();
    }

    /// One frame: `fr` = the two fighters (port, char, state), `local` = index (0/1) of the local player.
    /// `habits` = the current opponent's counts when habit tracking is on (updated in place).
    pub fn step(
        &mut self,
        table: &CoachTable,
        fr: [(i32, i32, Pl); 2],
        local: usize,
        habits: Option<&mut crate::livecoach_habits::Habits>,
    ) -> ([Option<OpenEvent>; 2], crate::livecoach_habits::HabitStep) {
        let ports = (fr[0].0, fr[1].0);
        if self.ports != Some(ports) {
            self.end_match();
            self.ports = Some(ports);
        }
        let opp = 1 - local;
        let (lc, oc) = (fr[local].1, fr[opp].1);
        let (lcu, ocu) = (lc.clamp(0, NCH as i32 - 1) as usize, oc.clamp(0, NCH as i32 - 1) as usize);
        let me = fr[local].2;

        // Session early-death tracking (stock lost below this matchup's early threshold).
        if let Some(pl) = self.prev_local {
            if me.stocks < pl.stocks {
                if let Some(k) = table.kill_pcts(ocu, lcu) {
                    if pl.percent < early_death_pct(&k) {
                        self.early[ocu][lcu] = self.early[ocu][lcu].saturating_add(1);
                    }
                }
            }
        }
        self.prev_local = Some(me);

        if let Some((_, left, _)) = self.line.as_mut() {
            *left = left.saturating_sub(1);
        }
        if self.line.is_some_and(|l| l.1 == 0) {
            self.line = None;
        }
        let prio = self.line.map_or(None, |l| Some(l.2));

        let evs = self.det.step([fr[0].2, fr[1].2]);
        if let Some(ev) = evs[local] {
            if prio.is_none_or(|p| p <= PRIO_CALLOUT) {
                if let Some(c) = table.conversion(lcu, ocu, ev.kind, ev.start_pct) {
                    self.line = Some((callout_line(&ev, oc, &c), CALLOUT_FRAMES, PRIO_CALLOUT));
                }
            }
        }

        // Opponent habits: count finished choices; show the read when a situation starts.
        let mut hs = crate::livecoach_habits::HabitStep::default();
        if let Some(h) = habits {
            hs = self.habit.step(fr[opp].2, me.x, self.det.in_conv());
            if let Some((s, o)) = hs.sample {
                h.add(s, o);
            }
            if let Some(s) = hs.trigger {
                let prio = self.line.map(|l| l.2);
                if prio.is_none_or(|p| p <= PRIO_HABIT) {
                    if let Some((o, k, n)) = h.read(s) {
                        self.line = Some((habit_line(s, o, k, n), HABIT_FRAMES, PRIO_HABIT));
                    }
                }
            }
        }

        if me.stocks != self.danger_stock && me.stocks > 0 && !is_dead(me.action) {
            if let Some(k) = table.kill_pcts(ocu, lcu) {
                if me.percent >= k.p25 {
                    self.danger_stock = me.stocks;
                    let n = self.early[ocu][lcu];
                    let early = (n > 0).then(|| (early_death_pct(&k), n));
                    self.line = Some((danger_line(oc, &k, early), DANGER_FRAMES, PRIO_DANGER));
                }
            }
        }
        (evs, hs)
    }

    pub fn view(&self) -> Option<CoachLineView> {
        self.line.map(|l| l.0)
    }
}

/// Harness-owned live coach controller (lives beside the eval bar; never in a static or rollback snapshot).
pub struct LiveCoach {
    enabled: bool,
    ranked: bool,
    table: Option<CoachTable>,
    load_tried: bool,
    brain: Box<Brain>,
    frames: u64,
    total_ns: u64,
    max_ns: u64,
    log: bool,
    logged_line: bool,
    /// Opponent habit tracking (`livecoach_habits`, default on with the coach).
    habits_on: bool,
    habits_save: bool,
    book: crate::livecoach_habits::Book,
    book_loaded: bool,
    /// Per-match resolution (done once when the pair of ports changes): local index and the opponent's book slot.
    match_ports: Option<(i32, i32)>,
    local: usize,
    opp_slot: Option<usize>,
    /// Per-port connect codes from a replay (else `MELEE_SLIPPI_CONNECT_CODES`); the local code from `--player`.
    codes: Option<[Option<String>; 4]>,
    player_code: Option<String>,
    salt: Option<Option<String>>,
    /// `MELEE_LIVECOACH_TRACE=1`: log the opponent's action changes (debugging the classifiers).
    trace: bool,
    trace_prev: i32,
}

impl LiveCoach {
    pub fn from_args(args: &[String], ranked: bool) -> Self {
        let want = args.iter().any(|a| a == "--livecoach") || crate::cfg::flag("livecoach", false);
        let mut lc = Self::new(want, ranked);
        lc.player_code = args.iter().position(|a| a == "--player").and_then(|i| args.get(i + 1)).filter(|c| c.contains('#')).cloned();
        lc
    }

    /// Codes per port from replay metadata (never logged).
    pub fn set_codes(&mut self, codes: [Option<String>; 4]) {
        self.codes = Some(codes);
        self.match_ports = None;
    }

    pub fn wants_codes(&self) -> bool {
        self.enabled && !self.ranked
    }

    pub fn set_habits(&mut self, on: bool) {
        self.habits_on = on;
        self.match_ports = None;
    }

    pub fn set_habits_save(&mut self, on: bool) {
        self.habits_save = on;
    }

    fn port_code(&self, port: i32) -> Option<String> {
        let p = usize::try_from(port).ok().filter(|&p| p < 4)?;
        if let Some(c) = &self.codes {
            return c[p].clone().filter(|s| !s.trim().is_empty());
        }
        let raw = std::env::var("MELEE_SLIPPI_CONNECT_CODES").ok()?;
        raw.split('\t').nth(p).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn salt(&mut self) -> Option<String> {
        self.salt
            .get_or_insert_with(|| crate::evalbar::load_or_create_salt(&crate::evalbar::default_ratings_path()).ok())
            .clone()
    }

    /// Match start: decide the local seat and the opponent's habit slot (allocates here only, not per frame).
    fn begin_match(&mut self, fr: &[(i32, i32, Pl); 2]) {
        self.match_ports = Some((fr[0].0, fr[1].0));
        let codes = [self.port_code(fr[0].0), self.port_code(fr[1].0)];
        // own code: --player (replays), else the Slippi login the session uses (never logged)
        let own = self.player_code.clone().or_else(|| {
            let c = melee_modes::tu::slippi_css::user().1;
            (!c.trim().is_empty()).then_some(c)
        });
        let mut how = "port preference";
        let mut local = None;
        if let Some(own) = own.as_deref() {
            if codes.iter().any(|c| c.is_some()) {
                if let Some(salt) = self.salt() {
                    let mine = crate::evalbar::hash_connect_code(&salt, own);
                    for i in 0..2 {
                        if mine.is_some() && codes[i].as_deref().and_then(|c| crate::evalbar::hash_connect_code(&salt, c)) == mine {
                            local = Some(i);
                            how = "own connect code";
                        }
                    }
                }
            }
        }
        self.local = local.unwrap_or_else(|| {
            let want = local_port_pref();
            if fr[1].0 == want { 1 } else { 0 }
        });
        let opp = 1 - self.local;
        self.opp_slot = None;
        if self.habits_on {
            if !self.book_loaded {
                self.book_loaded = true;
                if self.habits_save {
                    self.book = crate::livecoach_habits::load_book(&crate::livecoach_habits::default_habits_path());
                }
            }
            let key = match codes[opp].as_deref().and_then(|c| self.salt().and_then(|s| crate::evalbar::hash_connect_code(&s, c))) {
                Some(h) => h,
                None => format!("p{}/{}", fr[opp].0 + 1, fr[opp].1),
            };
            self.opp_slot = Some(self.book.slot(&key));
        }
        if self.log {
            eprintln!(
                "livecoach: match: local port {} ({how}), opponent port {} ({}), habits {}",
                fr[self.local].0 + 1,
                fr[opp].0 + 1,
                char_name(fr[opp].1),
                if self.opp_slot.is_some() { "on" } else { "off" }
            );
        }
    }

    pub fn new(want: bool, ranked: bool) -> Self {
        if want && ranked {
            eprintln!("livecoach: disabled (never allowed in ranked)");
        }
        let mut lc = Self {
            enabled: want && !ranked,
            ranked,
            table: None,
            load_tried: false,
            brain: Box::default(),
            frames: 0,
            total_ns: 0,
            max_ns: 0,
            log: std::env::var("MELEE_LIVECOACH_LOG").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes")),
            logged_line: false,
            habits_on: crate::cfg::flag("livecoach_habits", true),
            habits_save: crate::cfg::flag("livecoach_habits_save", false),
            book: Default::default(),
            book_loaded: false,
            match_ports: None,
            local: 0,
            opp_slot: None,
            codes: None,
            player_code: None,
            salt: None,
            trace: std::env::var("MELEE_LIVECOACH_TRACE").is_ok_and(|v| v.trim() == "1"),
            trace_prev: -1,
        };
        if lc.enabled {
            lc.ensure_loaded();
        }
        lc
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on && !self.ranked && !crate::evalbar::is_ranked_now();
        if self.enabled {
            self.ensure_loaded();
        } else {
            self.brain.end_match();
        }
    }

    fn ensure_loaded(&mut self) {
        if self.load_tried {
            return;
        }
        self.load_tried = true;
        let p = default_data_path();
        match CoachTable::load(&p) {
            Ok(t) => {
                eprintln!("livecoach: loaded {}", p.display());
                self.table = Some(t);
            }
            Err(e) => eprintln!("livecoach: table unavailable ({e}); coach stays off"),
        }
    }

    fn active(&self) -> bool {
        self.enabled && !self.ranked && !crate::evalbar::is_ranked_now()
    }

    /// Observe the frame after an engine tick (read-only; no-op when off, in ranked or outside a match).
    pub fn observe(&mut self, in_match: bool) {
        if !self.active() || !in_match {
            self.brain.end_match();
            self.match_ports = None;
            return;
        }
        if self.table.is_none() {
            return;
        }
        let t0 = Instant::now();
        let Some(fr) = capture() else {
            self.brain.end_match();
            return;
        };
        if self.match_ports != Some((fr[0].0, fr[1].0)) {
            self.begin_match(&fr);
        }
        let Some(table) = self.table.as_ref() else { return };
        let local = self.local;
        if self.trace {
            let a = fr[1 - local].2.action;
            if self.trace_prev != a {
                eprintln!("livecoach: trace frame {} opp action {} -> {}", self.frames, self.trace_prev, a);
                self.trace_prev = a;
            }
        }
        let habits = match self.opp_slot {
            Some(i) => self.book.entries.get_mut(i).map(|e| &mut e.1),
            None => None,
        };
        let had = habits.is_some();
        let (evs, hs) = self.brain.step(table, fr, local, habits);
        if had && hs.sample.is_some() {
            self.book.dirty = true;
        }
        let ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        self.frames += 1;
        self.total_ns = self.total_ns.saturating_add(ns);
        self.max_ns = self.max_ns.max(ns);
        if self.log {
            for e in evs.iter().flatten() {
                eprintln!("livecoach: opening port {} ({}) -> {:?} at {:.0}%", fr[e.attacker].0 + 1, char_name(fr[e.attacker].1), e.kind, e.start_pct);
            }
            if let (Some((s, o)), Some(i)) = (hs.sample, self.opp_slot) {
                let h = &self.book.entries[i].1;
                eprintln!(
                    "livecoach: habit frame {} {}: {} -> {:?} (n={})",
                    self.frames,
                    s.name(),
                    s.opt(o),
                    &h.c[s as usize][..],
                    h.total(s)
                );
            }
            match self.brain.view() {
                Some(v) if !self.logged_line => {
                    eprintln!("livecoach: line at match frame {}: {}", self.frames, v.as_str());
                    self.logged_line = true;
                }
                None => self.logged_line = false,
                _ => {}
            }
        }
    }

    pub fn view(&self) -> Option<CoachLineView> {
        if self.active() { self.brain.view() } else { None }
    }
}

impl Drop for LiveCoach {
    fn drop(&mut self) {
        if self.log {
            use crate::livecoach_habits::Sit;
            for (n, (_, h)) in self.book.entries.iter().enumerate() {
                for s in [Sit::Tech, Sit::Getup, Sit::Ledge, Sit::Oos, Sit::Approach] {
                    if h.total(s) > 0 {
                        eprintln!("livecoach: habits opponent #{} {}: {:?}", n + 1, s.name(), &h.c[s as usize][..]);
                    }
                }
            }
        }
        if self.habits_save && self.book.dirty {
            let p = crate::livecoach_habits::default_habits_path();
            match crate::livecoach_habits::save_book(&p, &self.book) {
                Ok(()) => eprintln!("livecoach: habits saved (hashes only)"),
                Err(e) => eprintln!("livecoach: habits save failed ({e})"),
            }
        }
        if self.frames > 0 {
            eprintln!(
                "livecoach: {} frames, mean {:.2} us, max {:.1} us",
                self.frames,
                self.total_ns as f64 / self.frames as f64 / 1e3,
                self.max_ns as f64 / 1e3
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: i32 = 14; // grounded neutral
    const DMG_FLY: i32 = 88; // DamageFlyN-ish (hitstun range 75..=91)
    const CAPTURE: i32 = 223; // grabbed

    fn pl(action: i32, percent: f32, air: bool) -> Pl {
        Pl { action, percent, stocks: 4, airborne: air, ..Default::default() }
    }

    fn run(det: &mut Detector, frames: &[[Pl; 2]]) -> Vec<(usize, OpenEvent)> {
        let mut out = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            for e in det.step(*f).into_iter().flatten() {
                out.push((i, e));
            }
        }
        out
    }

    #[test]
    fn neutral_win_then_reset() {
        let mut d = Detector::default();
        let mut f = vec![[pl(WAIT, 0.0, false), pl(WAIT, 30.0, false)]; 3];
        f.push([pl(WAIT, 0.0, false), pl(DMG_FLY, 42.0, true)]);
        f.extend(std::iter::repeat_n([pl(WAIT, 0.0, false), pl(DMG_FLY, 42.0, true)], 20));
        let ev = run(&mut d, &f);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].1, OpenEvent { attacker: 0, kind: Opening::NeutralWin, start_pct: 30.0 });
        // follow-up hits inside the conversion are not new openings
        let ev = run(&mut d, &[[pl(WAIT, 0.0, false), pl(DMG_FLY, 55.0, true)]]);
        assert!(ev.is_empty());
        // 46 grounded actionable frames end it; the next hit is a new neutral win
        let idle = vec![[pl(WAIT, 0.0, false), pl(WAIT, 55.0, false)]; 47];
        assert!(run(&mut d, &idle).is_empty());
        let ev = run(&mut d, &[[pl(WAIT, 0.0, false), pl(CAPTURE, 55.0, false)]]);
        assert_eq!(ev[0].1.kind, Opening::NeutralWin);
        assert_eq!(ev[0].1.start_pct, 55.0);
    }

    #[test]
    fn counter_hit_and_trade() {
        // P1 is being comboed by P0, then P1 hits P0 out of it: counter hit for attacker 1
        let mut d = Detector::default();
        let f = [
            [pl(WAIT, 10.0, false), pl(WAIT, 20.0, false)],
            [pl(WAIT, 10.0, false), pl(DMG_FLY, 32.0, true)],
            [pl(DMG_FLY, 24.0, true), pl(DMG_FLY, 32.0, true)],
        ];
        let ev = run(&mut d, &f);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].1.kind, Opening::NeutralWin);
        assert_eq!(ev[1].1, OpenEvent { attacker: 1, kind: Opening::CounterHit, start_pct: 10.0 });

        // both hit on the same frame: trade for both
        let mut d = Detector::default();
        let f = [
            [pl(WAIT, 10.0, false), pl(WAIT, 20.0, false)],
            [pl(DMG_FLY, 20.0, true), pl(DMG_FLY, 31.0, true)],
        ];
        let ev = run(&mut d, &f);
        assert_eq!(ev.len(), 2);
        assert!(ev.iter().all(|(_, e)| e.kind == Opening::Trade));
    }

    #[test]
    fn stock_loss_closes_conversion() {
        let mut d = Detector::default();
        let mut dead = pl(WAIT, 0.0, false);
        dead.stocks = 3;
        let f = [
            [pl(WAIT, 0.0, false), pl(WAIT, 100.0, false)],
            [pl(WAIT, 0.0, false), pl(DMG_FLY, 118.0, true)],
            [pl(WAIT, 0.0, false), dead],
            [pl(WAIT, 0.0, false), Pl { action: DMG_FLY, percent: 12.0, stocks: 3, airborne: true, ..Default::default() }],
        ];
        let ev = run(&mut d, &f);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[1].1.start_pct, 0.0);
    }

    fn table_bytes() -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        for v in [VERSION, NCH as u32, NOP as u32, NB as u32] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for i in 0..NCH * NCH * NOP * NB {
            // Fox (1) neutral-win vs Marth (18) at 80-99%: n=1000, 180 kills, avg 20.4
            let (n, k, d) = if i == ((NCH + 18) * NOP) * NB + 4 { (1000u32, 180u32, 20.4f32) } else if i == ((NCH + 18) * NOP) * NB + 5 { (150, 100, 30.0) } else { (0, 0, 0.0) };
            b.extend_from_slice(&n.to_le_bytes());
            b.extend_from_slice(&k.to_le_bytes());
            b.extend_from_slice(&d.to_le_bytes());
        }
        for i in 0..(NCH + 1) * NCH {
            // Marth (18) killing Fox (1): p25 72, p50 95
            let c = if i == 19 * NCH + 1 { (5000u32, 72.0f32, 95.0f32, 120.0f32) } else { (0, 0.0, 0.0, 0.0) };
            b.extend_from_slice(&c.0.to_le_bytes());
            for x in [c.1, c.2, c.3] {
                b.extend_from_slice(&x.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn table_lookup_and_lines() {
        let t = CoachTable::from_bytes(&table_bytes()).expect("parse");
        let c = t.conversion(1, 18, Opening::NeutralWin, 85.0).expect("cell");
        assert_eq!(c.n, 1000);
        assert!(t.conversion(1, 18, Opening::NeutralWin, 100.0).is_none(), "n < 200 skipped");
        assert!(t.conversion(1, 18, Opening::CounterHit, 85.0).is_none());
        let ev = OpenEvent { attacker: 0, kind: Opening::NeutralWin, start_pct: 85.2 };
        assert_eq!(callout_line(&ev, 18, &c).as_str(), "Neutral win @ 85% vs Marth - kill 18% | avg 20%");
        let k = t.kill_pcts(18, 1).expect("kill");
        assert_eq!(k.p25, 72.0);
        assert!(t.kill_pcts(2, 1).is_none());
        assert_eq!(early_death_pct(&k), 65.0);
        assert_eq!(danger_line(18, &k, None).as_str(), "Kill range vs Marth (>= 72%)");
        assert_eq!(danger_line(18, &k, Some((65.0, 3))).as_str(), "Kill range vs Marth (>= 72%) | died below 65% x3 this session");
        assert!(CoachTable::from_bytes(b"GMLCOACHxx").is_err());
        let _ = CoachTable::empty();
    }

    #[test]
    fn brain_callout_danger_once_per_stock_and_session_count() {
        let t = CoachTable::from_bytes(&table_bytes()).unwrap();
        let mut b = Brain::default();
        let fox = |a, p, s| (0, 1, Pl { action: a, percent: p, stocks: s, airborne: false, ..Default::default() });
        let marth = |a, p| (1, 18, Pl { action: a, percent: p, stocks: 4, airborne: false, ..Default::default() });
        b.step(&t, [fox(WAIT, 0.0, 4), marth(WAIT, 85.0)], 0, None);
        b.step(&t, [fox(WAIT, 0.0, 4), marth(DMG_FLY, 97.0)], 0, None);
        assert!(b.view().unwrap().as_str().starts_with("Neutral win @ 85% vs Marth"));
        for _ in 0..CALLOUT_FRAMES {
            b.step(&t, [fox(WAIT, 0.0, 4), marth(DMG_FLY, 97.0)], 0, None);
        }
        assert!(b.view().is_none(), "callout expires");
        // crossing 72%: warn once per stock
        b.step(&t, [fox(WAIT, 60.0, 4), marth(DMG_FLY, 97.0)], 0, None);
        b.step(&t, [fox(WAIT, 73.0, 4), marth(DMG_FLY, 97.0)], 0, None);
        assert_eq!(b.view().unwrap().as_str(), "Kill range vs Marth (>= 72%)");
        for _ in 0..DANGER_FRAMES + 5 {
            b.step(&t, [fox(WAIT, 74.0, 4), marth(DMG_FLY, 97.0)], 0, None);
        }
        assert!(b.view().is_none(), "warning shown once per stock");
        // die at 74% (above early threshold 65%) -> not counted; next stock die at 60% -> counted
        b.step(&t, [fox(5, 0.0, 3), marth(WAIT, 97.0)], 0, None);
        b.step(&t, [fox(WAIT, 60.0, 3), marth(WAIT, 97.0)], 0, None);
        b.step(&t, [fox(5, 0.0, 2), marth(WAIT, 97.0)], 0, None);
        b.step(&t, [fox(WAIT, 80.0, 2), marth(WAIT, 97.0)], 0, None);
        assert_eq!(b.view().unwrap().as_str(), "Kill range vs Marth (>= 72%) | died below 65% x1 this session");
    }
}
