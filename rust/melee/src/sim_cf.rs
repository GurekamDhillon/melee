//! `melee cf --slp REPLAY --req REQ.json --out CF.json`: offline counterfactuals ("what if...") for one replay
//! (look-ahead foundation M1; formats in coach/docs/cf-format.md).
//!
//! The replay plays forward as `golden --slp` does, every frame checked against the console's post-frame records
//! (action, position, facing, percent, stocks). At each requested moment (Slippi frame F, the state before F runs) a
//! `melee_engine::sim::SimSession` opens: the baseline branch replays the recorded inputs for the horizon, and each
//! alternative branch drives the player's port with a small input macro while the opponent keeps its recorded inputs
//! (opponent models are M2). Each branch's last state is scored with the eval bar's model, unrated (its neutral extra
//! features), from the player's side. A moment whose replay is already out of sync is written `diverged_skip`.
//!
//! The recorded inputs of the scripted port are withheld through `slpcheck::CPU_AI_PORTS` (`Replay_HasInput` then
//! returns 0 and the fighter reads the pad the sim sets); the replay's own frame counter steps in the session's
//! pre-tick callback. Both are game-crate statics the session's loads put back. No player names or codes are read or
//! written: players are `player_idx` 0 / 1 (lower / higher port).

use melee_engine::sim::{InputScript, Sim, SimFighter, SimSession, SimView};
use melee_types::PADStatus;
use std::process::ExitCode;
use std::time::Instant;

// ---- a small JSON reader (REQ.json) -------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, k: &str) -> Option<&J> {
        match self {
            J::Obj(m) => m.iter().find(|(a, _)| a == k).map(|x| &x.1),
            _ => None,
        }
    }
    fn num(&self, k: &str) -> Option<f64> {
        match self.get(k) {
            Some(J::Num(x)) => Some(*x),
            _ => None,
        }
    }
    fn str(&self, k: &str) -> Option<&str> {
        match self.get(k) {
            Some(J::Str(s)) => Some(s),
            _ => None,
        }
    }
    fn arr(&self, k: &str) -> &[J] {
        match self.get(k) {
            Some(J::Arr(v)) => v,
            _ => &[],
        }
    }
}

fn parse_json(src: &str) -> Result<J, String> {
    let b = src.as_bytes();
    let mut i = 0usize;
    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && (b[*i] as char).is_ascii_whitespace() {
            *i += 1;
        }
    }
    fn val(b: &[u8], i: &mut usize) -> Result<J, String> {
        ws(b, i);
        let c = *b.get(*i).ok_or("unexpected end")?;
        match c {
            b'{' => {
                *i += 1;
                let mut m = Vec::new();
                loop {
                    ws(b, i);
                    if b.get(*i) == Some(&b'}') {
                        *i += 1;
                        return Ok(J::Obj(m));
                    }
                    let J::Str(k) = val(b, i)? else { return Err("object key".into()) };
                    ws(b, i);
                    if b.get(*i) != Some(&b':') {
                        return Err(format!("':' expected at {i}"));
                    }
                    *i += 1;
                    let v = val(b, i)?;
                    m.push((k, v));
                    ws(b, i);
                    match b.get(*i) {
                        Some(b',') => *i += 1,
                        Some(b'}') => {}
                        _ => return Err(format!("',' or '}}' expected at {i}")),
                    }
                }
            }
            b'[' => {
                *i += 1;
                let mut v = Vec::new();
                loop {
                    ws(b, i);
                    if b.get(*i) == Some(&b']') {
                        *i += 1;
                        return Ok(J::Arr(v));
                    }
                    v.push(val(b, i)?);
                    ws(b, i);
                    match b.get(*i) {
                        Some(b',') => *i += 1,
                        Some(b']') => {}
                        _ => return Err(format!("',' or ']' expected at {i}")),
                    }
                }
            }
            b'"' => {
                *i += 1;
                let mut s = String::new();
                loop {
                    let c = *b.get(*i).ok_or("unterminated string")?;
                    *i += 1;
                    match c {
                        b'"' => return Ok(J::Str(s)),
                        b'\\' => {
                            let e = *b.get(*i).ok_or("bad escape")?;
                            *i += 1;
                            match e {
                                b'n' => s.push('\n'),
                                b't' => s.push('\t'),
                                b'r' => s.push('\r'),
                                b'b' | b'f' => {}
                                b'u' => {
                                    let h = std::str::from_utf8(b.get(*i..*i + 4).ok_or("bad \\u")?).map_err(|e| e.to_string())?;
                                    *i += 4;
                                    s.push(char::from_u32(u32::from_str_radix(h, 16).map_err(|e| e.to_string())?).unwrap_or('?'));
                                }
                                x => s.push(x as char),
                            }
                        }
                        _ => {
                            // multi-byte UTF-8: copy the whole sequence
                            let st = *i - 1;
                            let mut en = *i;
                            while en < b.len() && (b[en] & 0xC0) == 0x80 {
                                en += 1;
                            }
                            s.push_str(std::str::from_utf8(&b[st..en]).map_err(|e| e.to_string())?);
                            *i = en;
                        }
                    }
                }
            }
            b't' if b[*i..].starts_with(b"true") => {
                *i += 4;
                Ok(J::Bool(true))
            }
            b'f' if b[*i..].starts_with(b"false") => {
                *i += 5;
                Ok(J::Bool(false))
            }
            b'n' if b[*i..].starts_with(b"null") => {
                *i += 4;
                Ok(J::Null)
            }
            _ => {
                let st = *i;
                while *i < b.len() && matches!(b[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    *i += 1;
                }
                std::str::from_utf8(&b[st..*i]).ok().and_then(|t| t.parse().ok()).map(J::Num).ok_or_else(|| format!("bad value at {st}"))
            }
        }
    }
    let v = val(b, &mut i)?;
    let _ = (J::Null, J::Bool(false));
    Ok(v)
}

fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

// ---- input macros (ACT_GROUPS_V2 ids) ----------------------------------------------------------------------------

const B_A: u16 = 0x0100;
const B_B: u16 = 0x0200;
const B_X: u16 = 0x0400;
const B_Z: u16 = 0x0010;
const B_R: u16 = 0x0020;
const B_L: u16 = 0x0040;

const MAX_WAIT: u32 = 60;

/// The player's inputs can change what happens this frame: not KO'd, no hitlag, hitstun or shieldstun, and not in
/// a move with a hitbox out before its interrupt frame. Shield, shine and other cancelable states count (a jump out
/// of shield is a real option); an input the state ignores simply does nothing.
fn actionable(f: SimFighter) -> bool {
    let m = f.action;
    if (0..=12).contains(&m) || f.hitlag > 0.0 || (matches!(m, 75..=91) && f.hitstun > 0.0) {
        return false;
    }
    if matches!(m, 75..=91 | 181 | 183..=198 | 205 | 239..=243) && !f.allow_interrupt {
        return false;
    }
    !(f.attacking && !f.allow_interrupt)
}

/// The classes M1 drives. The rest (ledge, tech and passive classes, "other special") are written as skipped.
fn supported(act: i32) -> bool {
    (0..=25).contains(&act)
}

#[derive(Default)]
struct Macro {
    act: i32,
    /// +1 / -1: towards the opponent at the decision frame
    dir: i8,
    started_air: bool,
    /// the step the fighter was first seen airborne after a jump input (aerials, wavedash)
    air_at: Option<u32>,
    /// the step the fighter was first seen grounded (an airborne grab waits for the landing)
    ground_at: Option<u32>,
}

fn dir_sign(x: f32) -> i8 {
    if x < 0.0 {
        -1
    } else {
        1
    }
}

impl Macro {
    fn new(act: i32, me: Option<SimFighter>, opp: Option<SimFighter>) -> Self {
        let dir = match (me, opp) {
            (Some(m), Some(o)) => dir_sign(o.x - m.x),
            (Some(m), None) => dir_sign(m.facing),
            _ => 1,
        };
        Macro { act, dir, started_air: me.is_some_and(|m| m.airborne), ..Default::default() }
    }

    fn pad(&mut self, rel: u32, me: Option<SimFighter>) -> PADStatus {
        let mut p = PADStatus::zeroed();
        let d = self.dir as i32;
        let st = |v: i32| v.clamp(-127, 127) as i8;
        let air = me.is_some_and(|m| m.airborne);
        let face = me.map_or(d, |m| dir_sign(m.facing) as i32);
        if air && self.air_at.is_none() && rel > 0 {
            self.air_at = Some(rel);
        }
        if !air && self.ground_at.is_none() {
            self.ground_at = Some(rel);
        }
        // a jump first when the move is aerial and the fighter is on the ground
        let jump_then = |m: &mut Macro, p: &mut PADStatus, f: &mut dyn FnMut(&mut PADStatus)| {
            if m.started_air {
                if rel < 2 {
                    f(p);
                }
            } else if m.air_at.is_none() {
                if rel < 2 {
                    p.button |= B_X;
                }
            } else if let Some(a) = m.air_at {
                if rel >= a && rel < a + 2 {
                    f(p);
                }
            }
        };
        match self.act {
            0 => {}
            1 => {
                if rel < 16 {
                    p.stickX = st(-d * 127);
                }
            }
            2 => {
                if rel < 4 {
                    p.button |= B_X;
                }
            }
            3 => {
                if rel < 4 {
                    p.stickY = -127;
                }
            }
            4 => {
                if rel < 24 {
                    p.button |= B_R;
                    p.triggerRight = 255;
                }
            }
            5 | 6 => {
                if rel < 4 {
                    p.button |= B_R;
                    p.triggerRight = 255;
                    if rel >= 1 {
                        if self.act == 5 {
                            p.stickX = st(-d * 127);
                        } else {
                            p.stickY = -127;
                        }
                    }
                }
            }
            7 => {
                let mut dodge = |p: &mut PADStatus| {
                    p.button |= B_L;
                    p.triggerLeft = 255;
                    p.stickX = st(-d * 90);
                    p.stickY = -90;
                };
                jump_then(self, &mut p, &mut dodge);
            }
            8 => {
                if rel < 2 {
                    p.button |= B_A;
                }
            }
            9 => {
                if rel < 6 {
                    p.stickX = st(d * 127);
                }
                if (5..7).contains(&rel) {
                    p.button |= B_A;
                }
            }
            10 | 11 | 12 => {
                if rel < 5 {
                    match self.act {
                        10 => p.stickX = st(d * 50),
                        11 => p.stickY = 50,
                        _ => p.stickY = -60,
                    }
                    if rel >= 3 {
                        p.button |= B_A;
                    }
                }
            }
            13 => {
                if rel < 2 {
                    p.substickX = st(d * 127);
                }
            }
            14 => {
                if rel < 2 {
                    p.substickY = 127;
                }
            }
            15 => {
                if rel < 2 {
                    p.substickY = -127;
                }
            }
            16..=20 => {
                let act = self.act;
                let mut aerial = |p: &mut PADStatus| match act {
                    16 => p.button |= B_A,
                    17 => p.substickX = st(face * 127),
                    18 => p.substickX = st(-face * 127),
                    19 => p.substickY = 127,
                    _ => p.substickY = -127,
                };
                jump_then(self, &mut p, &mut aerial);
            }
            21 => {
                if let Some(g) = self.ground_at {
                    if rel >= g && rel < g + 2 {
                        p.button |= B_Z;
                    }
                }
            }
            22..=25 => {
                if rel < 2 {
                    p.button |= B_B;
                    match self.act {
                        23 => p.stickX = st(d * 127),
                        24 => p.stickY = 127,
                        25 => p.stickY = -127,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        p
    }
}

// ---- scoring -------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct End {
    frame: Option<crate::evalbar::FrameRaw>,
    me: Option<SimFighter>,
    opp: Option<SimFighter>,
}

fn outcome(start: &End, end: &End) -> String {
    let (Some(m0), Some(o0)) = (start.me, start.opp) else { return "unknown".into() };
    let (m1, o1) = (end.me.unwrap_or(SimFighter { stocks: m0.stocks - 1, ..m0 }), end.opp.unwrap_or(o0));
    let mut parts = Vec::new();
    if m1.stocks < m0.stocks {
        parts.push("lost stock".to_string());
    } else if m1.percent > m0.percent + 0.5 {
        parts.push(format!("took {:.0}%", m1.percent - m0.percent));
    } else {
        parts.push("no damage taken".into());
    }
    if o1.stocks < o0.stocks {
        parts.push("took a stock".into());
    } else if o1.percent > o0.percent + 0.5 {
        parts.push(format!("dealt {:.0}%", o1.percent - o0.percent));
    }
    parts.join(", ")
}

struct AltOut {
    act: i32,
    label: String,
    win: Option<f32>,
    outcome: String,
    skipped: Option<&'static str>,
    /// the player's action ids over the first steps (the macro check in the log)
    trace: Vec<i32>,
}

pub fn cf(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let (Some(slp), Some(req), Some(out)) = (get("--slp"), get("--req"), get("--out")) else {
        eprintln!("usage: melee cf --slp REPLAY.slp --req REQ.json --out CF.json [--iso DISC] [--replay-id ID] [--horizon N]");
        return ExitCode::from(2);
    };
    if crate::evalbar::is_ranked(args) {
        eprintln!("melee cf: refused in ranked");
        return ExitCode::from(2);
    }
    let rid = get("--replay-id").unwrap_or_else(|| std::path::Path::new(&slp).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let req = match std::fs::read_to_string(&req).map_err(|e| e.to_string()).and_then(|t| parse_json(&t)) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("melee cf: --req: {e}");
            return ExitCode::from(2);
        }
    };
    if req.str("format") != Some("GMCFREQ") {
        eprintln!("melee cf: --req is not a GMCFREQ file");
        return ExitCode::from(2);
    }
    let def_h = req.get("defaults").and_then(|d| d.num("horizon_frames")).unwrap_or(120.0) as u32;
    let h_over: Option<u32> = get("--horizon").and_then(|v| v.parse().ok());
    let mut moments: Vec<&J> = req.arr("moments").iter().filter(|m| m.str("replay_id") == Some(rid.as_str())).collect();
    moments.sort_by_key(|m| m.num("frame").unwrap_or(0.0) as i64);
    eprintln!("melee cf: {} moments for this replay", moments.len());
    let model = match crate::evalbar::EvalModel::load(&crate::evalbar::default_model_path()) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("melee cf: win% model: {e} (MELEE_EVALBAR_MODEL)");
            return ExitCode::FAILURE;
        }
    };
    let Ok(iso) = crate::iso_path(args) else {
        eprintln!("melee cf: no disc image (--iso or GW_ISO_VANILLA)");
        return ExitCode::from(2);
    };
    // the console's post-frame records (parity) and the two players' ports
    let data = match melee_data::slp::read_replay(&slp) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("melee cf: {e}");
            return ExitCode::from(2);
        }
    };
    let rec = match melee_data::replay::parse(&data, true) {
        Ok(r) => r,
        Err(_) => {
            eprintln!("melee cf: the replay does not parse");
            return ExitCode::from(2);
        }
    };
    let Some(post) = rec.post.as_ref() else {
        eprintln!("melee cf: no post-frame records");
        return ExitCode::from(2);
    };
    const SLOTS: usize = 8;
    let ports: Vec<usize> = (0..4).filter(|&p| (0..=(rec.last - rec.first) as usize).any(|f| post[f * SLOTS + p * 2].has)).collect();
    if ports.len() != 2 {
        eprintln!("melee cf: {} players: singles only", ports.len());
        return ExitCode::from(2);
    }
    // boot as golden --slp
    if let Err(er) = crate::set_engine_mods(args) {
        eprintln!("melee cf: mods: {er}");
        return ExitCode::FAILURE;
    }
    let (pl, scn, seed) = match crate::slp_open(&slp, None) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("melee cf: {e}");
            return ExitCode::from(2);
        }
    };
    // SAFETY: single-threaded start-up, before the engine reads them.
    unsafe {
        std::env::set_var("MELEE_TEST_SEED", seed.to_string());
        if std::env::var_os("MELEE_ENGINE_PRE_DRAWS").is_none() {
            std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "1");
        }
    }
    crate::replay_modes_active(pl.slippi_version());
    let booted = crate::engine_disc(&iso).and_then(|disc| melee_engine::Engine::boot_vs(disc, 64 << 20, melee_platform::PadSystem::headless(), scn));
    let at_proc_map = pl.r.version[0] < 3;
    crate::install_replay(pl);
    // the post-frame trace point the console recorded at (slpcheck's capture: Fighter_procMap / the camera callback)
    crate::slpcheck::install_capture(at_proc_map);
    let mut e = match booted {
        Ok(e) => e,
        Err(er) => {
            eprintln!("melee cf: {er}");
            return ExitCode::FAILURE;
        }
    };
    let errs: [i8; 4] = core::array::from_fn(|p| if ports.contains(&p) { 0 } else { -1 });
    let mut base: Option<melee_engine::snapshot::Base> = None;
    let mut first_div: Option<(i32, String)> = None;
    let mut entries: Vec<String> = Vec::new();
    let mut times: Vec<f64> = Vec::new();
    let t_all = Instant::now();
    let capture = |me_port: usize, opp_port: usize| -> End {
        End { frame: crate::evalbar::capture_live_frame().map(|x| x.0), me: melee_engine::sim::read_fighter(me_port), opp: melee_engine::sim::read_fighter(opp_port) }
    };
    let score = |end: &End, idx: usize| -> Option<f32> {
        let f = end.frame.as_ref()?;
        let p1 = model.eval_frame(f).1;
        Some(if idx == 0 { p1 } else { 1.0 - p1 })
    };
    for m in moments {
        let frame = m.num("frame").unwrap_or(0.0) as i32;
        let idx = (m.num("player_idx").unwrap_or(0.0) as usize).min(1);
        let horizon = h_over.or(m.num("horizon_frames").map(|x| x as u32)).unwrap_or(def_h).clamp(1, 600);
        let (me_port, opp_port) = (ports[idx], ports[1 - idx]);
        // play the recorded game up to the state before `frame`, checking every frame against the console
        while !e.ended && unsafe { crate::r_in() }.frame < frame - 1 {
            crate::slp_play::replay_frame();
            crate::slpcheck::cap_clear();
            if !e.tick() {
                break;
            }
            let f = unsafe { crate::r_in() }.frame;
            if first_div.is_none() && f >= rec.first && f <= rec.last {
                for &p in &ports {
                    let q = post[(f - rec.first) as usize * SLOTS + p * 2];
                    if !q.has {
                        continue;
                    }
                    let Some((action, x, y, facing, percent, stocks)) = crate::slpcheck::cap_post(p) else {
                        eprintln!("melee cf: no engine post-frame for port {} at frame {f}", p + 1);
                        first_div = Some((f, "absent".into()));
                        break;
                    };
                    let bad = if q.action != action {
                        Some("action")
                    } else if q.x.to_bits() != x.to_bits() || q.y.to_bits() != y.to_bits() {
                        Some("position")
                    } else if q.facing.to_bits() != facing.to_bits() {
                        Some("facing")
                    } else if q.percent.to_bits() != percent.to_bits() {
                        Some("percent")
                    } else if q.stocks != stocks {
                        Some("stocks")
                    } else {
                        None
                    };
                    if let Some(b) = bad {
                        eprintln!("melee cf: the replay diverged at frame {f} (player port {} {b})", p + 1);
                        first_div = Some((f, b.to_string()));
                        break;
                    }
                }
            }
        }
        let t0 = Instant::now();
        let at = unsafe { crate::r_in() }.frame;
        let in_sync = first_div.is_none() && at == frame - 1 && !e.ended;
        let alts_req = m.arr("alternatives");
        let mut alts: Vec<AltOut> = Vec::new();
        let mut base_win = None;
        let mut base_out = String::new();
        let mut t_dec: Option<i32> = None;
        if in_sync {
            let b = base.get_or_insert_with(melee_engine::snapshot::Base::capture);
            let mut s = SimSession::enter(&mut e, b, errs);
            s.set_pre_tick(|_, mask| {
                crate::slpcheck::CPU_AI_PORTS.store(mask, std::sync::atomic::Ordering::Relaxed);
                crate::slp_play::replay_frame();
            });
            let start = capture(me_port, opp_port);
            // returns the branch's end and the steps the player waited (recorded inputs) before the macro took over
            let run = |s: &mut SimSession, act: Option<i32>, trace: &mut Vec<i32>| -> (End, Option<u32>) {
                let mut sim = Sim::from_live(s);
                let mut last = capture(me_port, opp_port);
                let mut track = |rel: u32, v: &SimView, last: &mut End| {
                    if rel <= 24 {
                        trace.push(v.fighters[me_port].map_or(-1, |f| f.action));
                    }
                    let c = capture(me_port, opp_port);
                    if c.frame.is_some() {
                        *last = c;
                    } else {
                        // the scene ended (game over): the last live state, the player's stock count as it stands
                        last.me = c.me.or(last.me);
                        last.opp = c.opp.or(last.opp);
                    }
                };
                let mut waited = None;
                if let Some(a) = act {
                    // the decision frame: the player's first actionable frame at or after the moment (recorded inputs
                    // until then), at most MAX_WAIT frames
                    let mut w = 0;
                    if !melee_engine::sim::read_fighter(me_port).is_some_and(actionable) {
                        w = sim.step_with(MAX_WAIT.min(horizon), |rel, v| {
                            track(rel, v, &mut last);
                            !v.fighters[me_port].is_some_and(actionable)
                        });
                        if !melee_engine::sim::read_fighter(me_port).is_some_and(actionable) {
                            return (last, None);
                        }
                    }
                    waited = Some(w);
                    let mut mac = Macro::new(a, melee_engine::sim::read_fighter(me_port), melee_engine::sim::read_fighter(opp_port));
                    sim.set_input(me_port, InputScript::Driver(Box::new(move |rel, v: &SimView| mac.pad(rel - w, v.fighters[me_port]))));
                }
                let left = horizon.saturating_sub(sim.rel());
                sim.step_with(left, |rel, v| {
                    track(rel, v, &mut last);
                    true
                });
                (last, waited)
            };
            let mut tr = Vec::new();
            let (bend, _) = run(&mut s, None, &mut tr);
            base_win = score(&bend, idx);
            base_out = outcome(&start, &bend);
            eprintln!("melee cf: moment {frame} p{idx}: baseline win {:?} ({base_out}); actions {:?}", base_win, &tr[..tr.len().min(12)]);
            for a in alts_req {
                let act = a.num("act_id").unwrap_or(-1.0) as i32;
                let label = a.str("label").unwrap_or("").to_string();
                if !supported(act) {
                    alts.push(AltOut { act, label, win: None, outcome: String::new(), skipped: Some("unsupported in M1"), trace: Vec::new() });
                    continue;
                }
                let mut tr = Vec::new();
                let (end, waited) = run(&mut s, Some(act), &mut tr);
                let Some(w) = waited else {
                    alts.push(AltOut { act, label, win: None, outcome: String::new(), skipped: Some("the player cannot act within 60 frames"), trace: tr });
                    continue;
                };
                t_dec = Some(frame + w as i32);
                let w = score(&end, idx);
                let o = outcome(&start, &end);
                eprintln!("melee cf:   alt {act} {label}: win {:?} ({o}); actions {:?}", w, &tr[..tr.len().min(16)]);
                alts.push(AltOut { act, label, win: w, outcome: o, skipped: None, trace: tr });
            }
            drop(s);
            crate::slpcheck::CPU_AI_PORTS.store(0, std::sync::atomic::Ordering::Relaxed);
        }
        let dt = t0.elapsed().as_secs_f64();
        times.push(dt);
        eprintln!("melee cf: moment {frame}: {:.1} ms", dt * 1e3);
        // the entry
        let mut o = String::new();
        o += &format!("    {{\"replay_id\": {}, \"frame\": {frame}, \"player_idx\": {idx}, \"t_dec\": {}, \"horizon_frames\": {horizon}, \"opponent_mode\": \"recorded\", ", jstr(&rid), t_dec.unwrap_or(frame));
        if !in_sync {
            let why = match &first_div {
                Some((f, b)) => format!("the replay went out of sync at frame {f} ({b})"),
                None => "the moment is past the replay's end".into(),
            };
            o += &format!("\"parity_status\": \"diverged_skip\", \"note\": {}, \"alternatives\": []}}", jstr(&why));
        } else {
            let bw = base_win.unwrap_or(f32::NAN);
            o += &format!("\"parity_status\": \"ok\", \"sim_ms\": {:.1}, \"baseline\": {{\"win_pct\": {:.4}, \"outcome\": {}}}, \"alternatives\": [", dt * 1e3, bw, jstr(&base_out));
            let mut first = true;
            for a in &alts {
                if !first {
                    o += ", ";
                }
                first = false;
                match (a.skipped, a.win) {
                    (None, Some(w)) if bw.is_finite() => {
                        o += &format!(
                            "{{\"act_id\": {}, \"label\": {}, \"win_pct\": {:.4}, \"delta_win_pct\": {:.4}, \"outcome\": {}, \"confidence\": \"low\", \"actions\": {:?}}}",
                            a.act,
                            jstr(&a.label),
                            w,
                            w - bw,
                            jstr(&a.outcome),
                            &a.trace[..a.trace.len().min(12)]
                        );
                    }
                    (why, _) => {
                        o += &format!("{{\"act_id\": {}, \"label\": {}, \"skipped\": {}}}", a.act, jstr(&a.label), jstr(why.unwrap_or("not scored")));
                    }
                }
            }
            o += "]}";
        }
        entries.push(o);
    }
    let gen = format!("melee cf {} (M1: recorded opponent, unrated board-state win%)", melee_core::VERSION);
    let txt = format!("{{\n  \"format\": \"GMCF\", \"version\": 1, \"fake\": false, \"generator\": {},\n  \"moments\": [\n{}\n  ]\n}}\n", jstr(&gen), entries.join(",\n"));
    if let Err(er) = std::fs::write(&out, txt) {
        eprintln!("melee cf: {out}: {er}");
        return ExitCode::FAILURE;
    }
    let mean = if times.is_empty() { 0.0 } else { times.iter().sum::<f64>() / times.len() as f64 };
    eprintln!("melee cf: {} moments written to CF.json, {:.1} ms per moment (sim), {:.2} s total", times.len(), mean * 1e3, t_all.elapsed().as_secs_f64());
    ExitCode::SUCCESS
}
