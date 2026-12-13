//! `melee slpcheck --slp FILE [--frames N]`: a Slippi replay as a direct oracle. The engine runs the replay's pre-frame
//! inputs (the existing `Replay_*` hooks), and after every frame the fighter state is compared with the console's own
//! Post-Frame Update (0x38) of that frame. No C run is involved. Also holds the Game Start (0x36) -> scene conversion
//! that `golden --slp` uses.
//!
//! The reader is `melee_data::slp` (written from the public spec); the comparison list and the Slippi version rules
//! (a field is checked only when the file's payload carries it) are in notes/slpcheck.md.

use melee_data::slp::{self, GameInfo, Slp};
use melee_engine::scenario::{PlayerSpec, Scenario};

/// A Game Start block turned into the engine's scene, plus what could not be applied (recorded, not hidden).
pub struct Converted {
    pub scn: Scenario,
    pub notes: Vec<String>,
}

/// Game Start -> `Scenario`: stage, ports and player types, characters, costumes, stocks, timer, teams, items setting.
/// Ports keep the file's player index (the engine's hash/fighter slot is the port). A CPU slot stays a CPU slot fed
/// its recorded pre-frame inputs (`CPU_MODE`): the inputs are the AI's output, and the CPU think still draws the RNG.
/// UCF toggle words are only recorded (see [`ucf_summary`]); the vanilla sim stays default.
/// Per-port attack / defense ratios of the Game Start (`SceneLaunch_PlayerRatio`); -1 = unset.
static mut SLP_RATIO: [[f32; 2]; 6] = [[-1.0; 2]; 6];

pub fn convert(s: &Slp) -> Result<Converted, String> {
    unsafe {
        SLP_RATIO = [[-1.0; 2]; 6];
        melee_modes::tu::gmscenelaunch::ext::hook::SceneLaunch_PlayerRatio =
            Some(|i, w| if (0..6).contains(&i) && (0..2).contains(&w) { unsafe { SLP_RATIO[i as usize][w as usize] } } else { -1.0 });
    }
    let cpu_mode = CPU_MODE.load(std::sync::atomic::Ordering::Relaxed);
    let info: &GameInfo = s.info.as_ref().ok_or("the replay has no Game Start block")?;
    let mut notes = Vec::new();
    let mut scn = Scenario::parse("")?;
    scn.stage = info.stage() as i32;
    // Up-front domain checks (a malformed or synthetic Game Start must be refused, not reach the sim): the VS stage
    // range (external ids 2..=32), and per present player the team (0..=2 in a teams match; a real file's spawn point may be 255, unset)
    // an m-ex replay (its disc's codes.gct in the Gecko list) may name the disc's added stages (ACE v2.0.1: up to 365);
    // an id the mounted disc does not carry resolves to no stage as it mounts
    let mex_stages = slp::akaneia_codeset(&s.gecko) && info.stage() >= 2;
    if !(2..=32).contains(&info.stage()) && !mex_stages {
        return Err(format!("stage id {} is not a VS stage (2..=32)", info.stage()));
    }
    for i in 0..4 {
        let p = info.player(i);
        if p.ptype > 1 {
            continue;
        }
        if info.is_teams() && p.team > 2 {
            return Err(format!("p{}: team {} is outside 0..=2", i + 1, p.team));
        }
    }
    let mut max_stocks = 0;
    let akaneia = slp::akaneia_codeset(&s.gecko);
    for i in 0..4 {
        let p = info.player(i);
        match p.ptype {
            0 | 1 => {}
            2 => {
                notes.push(format!("p{} demo slot ignored", i + 1));
                continue;
            }
            _ => continue,
        }
        if p.ptype == 1 {
            match cpu_mode {
                0 => notes.push(format!("p{} is a CPU (level {}); run as a human on its recorded inputs", i + 1, p.cpu_level)),
                1 => notes.push(format!("p{} is a CPU (level {}); a CPU slot fed its recorded inputs", i + 1, p.cpu_level)),
                _ => {
                    notes.push(format!("p{} is a CPU (level {}); run by the engine's own CPU AI", i + 1, p.cpu_level));
                    CPU_AI_PORTS.fetch_or(1 << i, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
        // on an Akaneia replay (its codes.gct in the Gecko list) the ids past 25 are the disc's m-ex fighters: resolved
        // through MxDt.dat once the disc mounts (needs the Akaneia disc); anywhere else they are refused
        let ckind = if p.ckind > 25 {
            // no fixed upper bound: Akaneia's external ids stop at 32, ACE v2.0.1's reach 65 (Sub-Zero); an id the
            // mounted disc does not carry fails to resolve as the disc mounts
            if !akaneia {
                return Err(format!("p{}: character id {} is outside the 26-character roster", i + 1, p.ckind));
            }
            melee_engine::scenario::pending_fighter_token(&format!("mexext:{}", p.ckind))
        } else {
            p.ckind as i32
        };
        // the console's attack / defense ratios (PlayerInitData +0x18/+0x1C) go in through SceneLaunch_PlayerRatio
        unsafe { SLP_RATIO[i] = [p.offense, p.defense] };
        if p.scale != 1.0 {
            notes.push(format!("p{} model scale {} not applied", i + 1, p.scale));
        }
        if p.damage_start != 0 || p.damage_spawn != 0 {
            notes.push(format!("p{} start/spawn damage {}/{} not applied", i + 1, p.damage_start, p.damage_spawn));
        }
        if p.bitfield & 0x7F != 0 {
            notes.push(format!("p{} player bitfield {:#04x} (stamina/silent/low gravity/invisible/metal...) not applied", i + 1, p.bitfield));
        }
        max_stocks = max_stocks.max(p.stocks as i32);
        scn.players[i] = Some(PlayerSpec {
            ckind,
            // `--cpu-slots` / `--cpu-ai` (covtest, notes/coverage-testing.md): a CPU stays a CPU slot (Gm_PKind_Cpu), as the
            // console's playback keeps it; default: a human
            slot_type: if cpu_mode > 0 && p.ptype == 1 { 1 } else { 0 },
            // the console keeps the Game Start's level byte for humans too (it seeds ftCo_800B9704's cpu.x34;
            // Dolphin oracle, 18e83ec4: level 1 -> 178, our default 0 -> 196)
            cpu_level: p.cpu_level as i32,
            color: p.costume as i32,
            team: if info.is_teams() { p.team as i32 } else { -1 },
            stocks: p.stocks as i32,
            handicap: p.handicap as i32,
            cpu_idle: false,
            sub_color: p.team_shade as i32,
            // the console's spawn point: the CSS's, or on a 1.x replay the 20XX Neutral Spawn code's CSS half (first
            // port's team on points 0 and 3, the other team on 1 and 2; FFA in port order)
            spawn_pos: p.spawn_pos as i32,
        });
    }
    if scn.players.iter().flatten().count() < 2 {
        return Err("fewer than two fighters".into());
    }
    // Game Bitfield 1: mode (0 time, 1 stock), timer behaviour; the timer is in seconds
    scn.rule_match = match info.game_mode() {
        0 => 0,
        1 => 1,
        m => return Err(format!("game mode {m} (coin/bonus) is not a VS match")),
    };
    match info.timer_behavior() {
        2 => {
            scn.time_limit = info.timer_secs() as i32;
            scn.rule_minutes = info.timer_secs().div_ceil(60) as i32;
        }
        0 => {
            scn.time_limit = 0;
            scn.rule_minutes = 0;
        }
        b => {
            scn.time_limit = 0;
            scn.rule_minutes = 0;
            notes.push(format!("timer behaviour {b} (count up) run as no timer"));
        }
    }
    scn.rule_stocks = max_stocks;
    scn.teams = info.is_teams() as i32;
    // Game Bitfield 2 bit 0: StartMeleeRules.friendly_fire (Team Attack). Every 2019 Gang-Steals doubles file has it on;
    // left at the saved default (off) a teammate's hit never landed (201 of 203 teams files diverged at one).
    scn.friendly_fire = (info.bitfield2() & 1) as i32;
    // Pausing off, whatever the file's rule (Game Bitfield 3 bit 0x08, StartMeleeRules.disable_pausing): a console pause
    // takes no gameplay frames, so the replay records neither the pause nor the unpause and simply goes on. With the
    // pads fed, an engine pause (a START press, or the team stock steal's START) would swallow replay frames.
    scn.pause = 0;
    scn.item_freq = if info.item_spawn() < 0 { -2 } else { info.item_spawn() as i32 };
    if info.item_spawn() >= 0 {
        notes.push(format!("items on (frequency {}), item mask {:02x?} applied (StartMeleeRules.x20)", info.item_spawn(), info.item_bits()));
    }
    if info.damage_ratio() != 1.0 {
        notes.push(format!("damage ratio {} not applied", info.damage_ratio()));
    }
    if info.bomb_rain() != 0 {
        notes.push("bomb rain on".into());
    }
    if s.pal {
        notes.push("PAL on (not applied)".into());
    }
    if s.frozen_ps {
        notes.push("frozen Pokemon Stadium on".into());
    }
    Ok(Converted { scn, notes })
}

/// How `convert` runs a CPU slot: 0 `--cpu-human` a human on its recorded inputs, 1 (default, `--cpu-slots`) a CPU slot on
/// its recorded inputs, 2 `--cpu-ai` a CPU slot the engine's own AI drives (no recorded inputs for that port; covtest's AI
/// check). A CPU slot is the default: the console's CPU think draws the RNG between the Pre-Frame seed and the stage procs
/// (Dream Land's Whispy timer, grOldPupupu_802113E0; Hero's Oct-23 vs-CPU files ran wind 230 frames late as a human).
pub static CPU_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
/// Ports (bit per port) whose recorded inputs `Replay_HasInput` withholds under `--cpu-ai`.
pub static CPU_AI_PORTS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// `dashback/shield-drop` toggle words of the ports in use: 0 off, 1 UCF, 2 Dween.
pub fn ucf_summary(s: &Slp) -> String {
    let mut parts = Vec::new();
    for i in 0..4 {
        if s.info.as_ref().is_some_and(|g| g.player(i).ptype < 2) {
            parts.push(format!("{}{}", s.dashback[i], s.shield_drop[i]));
        }
    }
    parts.join("/")
}

/// Short fixed-width stage / roster summary for the CSV.
fn roster(s: &Slp) -> String {
    let Some(g) = s.info.as_ref() else { return String::new() };
    (0..4).filter(|&i| g.player(i).ptype < 2).map(|i| format!("p{}:{}", i + 1, g.player(i).ckind)).collect::<Vec<_>>().join("+")
}

// ---- capture of the engine's post-frame state ---------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Cap {
    action: u16,
    x: f32,
    y: f32,
    facing: f32,
    percent: f32,
    stocks: u8,
    state_frame: f32,
    shield: f32,
    last_attack: u8,
    combo: u8,
    hitlag: f32,
    airborne: u8,
    cand: [i64; 6],
}

static mut CAP: [Option<Cap>; 4] = [None; 4];
/// Slippi 1.x/2.x recorded post-frame at `Fighter_procMap`, 3.x at `Fighter_UnkCallCameraCallback` (gw_Replay_TraceAtProcMap)
static mut AT_PROC_MAP: bool = false;

/// Route the fighter code's trace hook (`ftReplay_TraceFighter`, run at the end of `Fighter_procMap`, the end of the
/// frame's collision work as Slippi's post-frame is) into [`CAP`]. Before this only the replay input hooks were set.
fn install_capture(at_proc_map: bool) {
    use melee_fighter::platform::hook as h;
    unsafe {
        AT_PROC_MAP = at_proc_map;
        h::Replay_Tracing = Some(|| 1);
        h::Replay_TraceAtProcMap = Some(|| unsafe { AT_PROC_MAP } as i32);
        h::Replay_TraceFighter = Some(|port, fol, _ck, action, x, y, facing, pct, stocks, _ax, _ay, _kx, _ky, _gx| {
            if fol != 0 || !(0..4).contains(&port) {
                return;
            }
            let g = melee_fighter::player::get_entity(port);
            if g.is_null() || (*g).user_data.is_null() {
                return;
            }
            let fp = &*((*g).user_data as *const melee_types::Fighter);
            CAP[port as usize] = Some(Cap {
                action: action as u16,
                x,
                y,
                facing,
                percent: pct,
                stocks: stocks as u8,
                state_frame: fp.cur_anim_frame,
                shield: fp.shield_health,
                last_attack: fp.x208C as u8,
                combo: fp.x2090 as u8,
                hitlag: fp.dmg.x195c_hitlag_frames,
                airborne: (fp.ground_or_air != melee_types::GA_Ground) as u8,
                cand: [fp.x2068_attackID as i64, fp.x208C as i64, fp.x2090 as i64, fp.x2092 as i64, fp.x2098 as i64, fp.x206C_attack_instance as i64],
            });
        });
    }
}

/// EXPERIMENTAL (env SLPCHECK_SEEDS=1; unexplained, see notes/slpcheck.md): first fighter whose RNG state at its pre-frame point differs from the Random Seed its Pre-Frame Update (0x37) recorded:
/// (frame, port, engine seed, recorded seed). The pre-frame point is `Fighter_procInput` (Slippi hooks 0x8006B0E0, the
/// `Replay_HasInput` call), so a mismatch means the engine drew a different number of random values earlier in that frame.
static mut SEED_FIRST: Option<(i32, i32, u32, u32)> = None;
static mut SEED_PROBE: bool = false;
static mut RESEED_PRE: bool = false;
/// The file's UCF 0.7x tumble code is on (set before the engine boot, applied after it).
static mut UCF07_TUMBLE: bool = false;
static mut SLP_SEED: u32 = 0;
/// The Game Start's item-spawn mask (StartMeleeRules.x20), or None when items are off or the file has no Game Start.
static mut SLP_ITEM_MASK: Option<u64> = None;
static mut SEEDLOG_LAST: u32 = 0;
/// Online replays: the console's forced frame seed minus the Frame Start event's (a multiple of 0x10000).
static mut FS_OFFSET: u32 = 0;

use melee_data::player::online_forced_seed;

pub(crate) fn seed_probe(port: i32, fol: i32) {
    unsafe {
        if std::env::var_os("SLPCHECK_SEEDLOG").is_some() && fol == 0 {
            let st = melee_runtime::tu::random::global::state();
            let eng = *melee_runtime::tu::random::HSD_RandCurrentSeed(st);
            let rec = crate::r_in().input(port, false).map(|i| i.seed).unwrap_or(0);
            let f = crate::r_in().frame();
            let steps = |a: u32, b: u32| -> i32 {
                let mut x = a;
                for k in 0..20000 {
                    if x == b {
                        return k;
                    }
                    x = x.wrapping_mul(214013).wrapping_add(2531011);
                }
                -1
            };
            eprintln!("SEEDLOG f{f} p{port} prev_to_rec={} prev_to_eng={} eng_to_rec={}", steps(SEEDLOG_LAST, rec), steps(SEEDLOG_LAST, eng), steps(eng, rec));
            SEEDLOG_LAST = rec;
        }
        if RESEED_PRE && fol == 0 && crate::r_in().frame() > -123 {
            if let Some(rec) = crate::r_in().input(port, false).map(|i| i.seed) {
                if rec != 0 {
                    melee_runtime::tu::random::global::state().set_logic_seed(rec);
                }
            }
        }
        if !SEED_PROBE || fol != 0 || SEED_FIRST.is_some() || crate::r_in().frame() <= -123 {
            return;
        }
        let pl = crate::r_in();
        let Some(rec) = pl.input(port, false).map(|i| i.seed) else { return };
        let st = melee_runtime::tu::random::global::state();
        let eng = *melee_runtime::tu::random::HSD_RandCurrentSeed(st);
        if eng != rec && rec != 0 {
            SEED_FIRST = Some((pl.frame(), port, eng, rec));
        }
    }
}

const FIELDS: [&str; 12] =
    ["x", "y", "facing", "percent", "action", "state_frame", "shield", "stocks", "last_attack", "combo", "hitlag", "airborne"];

fn fbits(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

/// Compare one fighter with its Post-Frame row. Fields the file does not carry are skipped.
/// Returns (field index, engine value, replay value) for every differing field.
fn compare(c: &Cap, p: &slp::Post) -> Vec<(usize, String, String)> {
    let mut d = Vec::new();
    let mut f = |k: usize, e: String, r: String| d.push((k, e, r));
    if !fbits(c.x, p.x) {
        f(0, format!("{:?}", c.x), format!("{:?}", p.x));
    }
    if !fbits(c.y, p.y) {
        f(1, format!("{:?}", c.y), format!("{:?}", p.y));
    }
    if !fbits(c.facing, p.facing) {
        f(2, format!("{:?}", c.facing), format!("{:?}", p.facing));
    }
    if !fbits(c.percent, p.percent) {
        f(3, format!("{:?}", c.percent), format!("{:?}", p.percent));
    }
    if c.action != p.action {
        f(4, c.action.to_string(), p.action.to_string());
    }
    if let Some(r) = p.state_frame {
        if !fbits(c.state_frame, r) {
            f(5, format!("{:?}", c.state_frame), format!("{:?}", r));
        }
    }
    if !fbits(c.shield, p.shield) {
        f(6, format!("{:?}", c.shield), format!("{:?}", p.shield));
    }
    if c.stocks != p.stocks {
        f(7, c.stocks.to_string(), p.stocks.to_string());
    }
    if c.last_attack != p.last_attack {
        f(8, c.last_attack.to_string(), p.last_attack.to_string());
    }
    if c.combo != p.combo {
        f(9, c.combo.to_string(), p.combo.to_string());
    }
    if let Some(r) = p.hitlag {
        if !fbits(c.hitlag, r) {
            f(10, format!("{:?}", c.hitlag), format!("{:?}", r));
        }
    }
    if let Some(r) = p.airborne {
        if c.airborne != r {
            f(11, c.airborne.to_string(), r.to_string());
        }
    }
    d
}

/// The replay-tier check for other playbacks (`melee clip`): each frame's fighters against the file's Post-Frame rows,
/// as `slpcheck` compares them (the same trace hook and [`compare`]). Observation only: the trace hook reads the
/// fighters and changes nothing (a `play --replay` hash log equals slpcheck's row for row).
pub(crate) struct Verify {
    first_frame: i32,
    posts: Vec<Vec<Option<slp::Post>>>,
    pub compared: u64,
}

impl Verify {
    /// Parse `data` and route the trace hook; call before the engine boots (as slpcheck does).
    pub fn new(data: &[u8]) -> Result<Verify, String> {
        let file = slp::parse(data, true)?;
        install_capture(file.version[0] < 3);
        let posts = (0..4).map(|p| file.post_by_port(p)).collect();
        Ok(Verify { first_frame: file.first_frame, posts, compared: 0 })
    }

    /// Before each engine tick.
    pub fn begin(&self) {
        unsafe { CAP = [None; 4] };
    }

    /// After the tick that ran replay frame `fr`: the first difference, as "port N field engine=.. replay=..".
    pub fn check(&mut self, fr: i32) -> Option<String> {
        for port in 0..4 {
            let Some(Some(p)) = self.posts[port].get((fr - self.first_frame).max(0) as usize).filter(|_| fr >= self.first_frame) else { continue };
            let Some(c) = (unsafe { CAP[port] }) else {
                return Some(format!("port {} absent (replay action {})", port + 1, p.action));
            };
            self.compared += 1;
            if let Some((k, ev, rv)) = compare(&c, p).into_iter().next() {
                return Some(format!("port {} field {} engine={ev} replay={rv}", port + 1, FIELDS[k]));
            }
        }
        None
    }
}

#[derive(Clone, Debug)]
struct First {
    frame: i32,
    port: usize,
    field: &'static str,
    engine: String,
    replay: String,
}

pub fn slpcheck(args: &[String]) -> std::process::ExitCode {
    use std::process::ExitCode;
    // `--list`: many replays, N at a time (slpbatch.rs)
    if args.iter().any(|a| a == "--list") {
        return crate::slpbatch::batch(args);
    }
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let Some(path) = get("--slp") else {
        eprintln!("usage: melee slpcheck --slp FILE [--frames N] [--iso DISC.iso] [--csv SUMMARY.csv] [--no-resync] [--play-seeds] [--gecko] [--cpu-slots | --cpu-ai] [--time [--time-csv FILE]] [--render [--render-scale N]]");
        return ExitCode::from(2);
    };
    let iso = get("--iso").or_else(|| std::env::var("GW_ISO_VANILLA").ok());
    let Some(iso) = iso else {
        eprintln!("melee slpcheck: no disc (--iso or GW_ISO_VANILLA)");
        return ExitCode::from(2);
    };
    let name = std::path::Path::new(&path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let data = match melee_data::slp::read_replay(&path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("melee slpcheck: {name}: {e}");
            return ExitCode::from(2);
        }
    };
    let file = match slp::parse(&data, true) {
        Ok(s) => s,
        Err(e) => {
            return finish(args, &name, &Summary { status: format!("parse-error: {e}"), ..Default::default() });
        }
    };
    // an Akaneia replay with one of the disc's m-ex fighters runs on the Akaneia disc (GW_ISO_AKANEIA) unless --iso names
    // one; its vanilla-roster games stay on the vanilla disc (the console ran the same retail code for them)
    let iso = match (get("--iso"), std::env::var("GW_ISO_AKANEIA")) {
        (None, Ok(ak)) if slp::akaneia_codeset(&file.gecko) && file.info.as_ref().is_some_and(|g| (0..4).any(|i| g.player(i).ptype <= 1 && g.player(i).ckind > 25)) => ak,
        _ => iso,
    };
    // which disc the replay is played on: Akaneia when the file carries its marker code (and is played on that disc)
    let ak_disc = std::env::var("GW_ISO_AKANEIA").is_ok_and(|a| a == iso);
    println!("slpcheck: {name}: disc={}", if ak_disc { "akaneia" } else if slp::akaneia_codeset(&file.gecko) { "akaneia-codes-on-other-disc" } else if std::env::var("GW_ISO_VANILLA").is_ok_and(|v| v == iso) { "vanilla" } else { "other" });
    let mut sm = Summary {
        version: file.version_str(),
        stage: file.info.as_ref().map_or(0, |g| g.stage() as i32),
        roster: roster(&file),
        ucf: ucf_summary(&file),
        frozen_ps: file.frozen_ps,
        pal: file.pal,
        gecko_codes: slp::gecko_codes(&file.gecko).len(),
        gecko_hash: gecko_hash(&file.gecko),
        replay_frames: (file.last_frame - file.first_frame + 1).max(0),
        ..Default::default()
    };
    if args.iter().any(|a| a == "--gecko") {
        for c in slp::gecko_codes(&file.gecko) {
            println!("GECKO {:02X} {:08X} lines={} hash={:016x}", c.kind, c.addr, c.lines, c.hash);
        }
        if let Some(out) = std::env::var_os("SLPCHECK_GECKO_RAW") {
            let _ = std::fs::write(out, &file.gecko);
        }
    }
    if args.iter().any(|a| a == "--cpu-ai") {
        CPU_MODE.store(2, std::sync::atomic::Ordering::Relaxed);
    } else if args.iter().any(|a| a == "--cpu-slots") {
        CPU_MODE.store(1, std::sync::atomic::Ordering::Relaxed);
    } else if args.iter().any(|a| a == "--cpu-human") {
        CPU_MODE.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    let conv = match convert(&file) {
        Ok(c) => c,
        Err(e) => {
            sm.status = format!("refused: {e}");
            return finish(args, &name, &sm);
        }
    };
    sm.notes = conv.notes.join("; ");
    let mut pl = melee_data::player::Player::new(melee_data::player::Env { resync: !args.iter().any(|a| a == "--no-resync"), identity: None, ..Default::default() });
    if pl.env.slippi_codes.is_none() && slp::online_codeset(&file.gecko) {
        pl.env.slippi_codes = Some("online".into());
    }
    crate::set_replay_db_level(melee_data::slp::db_level_code(&file.gecko));
    pl.load_slp(&path, &data, false);
    for l in pl.log.drain(..) {
        eprintln!("melee: {l}");
    }
    if !pl.active {
        sm.status = "refused: the replay player refused the file".into();
        return finish(args, &name, &sm);
    }
    // DOL referee native-records mode (MELEE_REFEREE_NATIVE): retail functions on the live records, the replay's own
    // Gecko list applied to the guest image
    #[cfg(feature = "referee")]
    melee_engine::live_referee::init(&file.gecko);
    pl.frame = -124; // gw_Replay_ApplyMatch arms the counter: the first Replay_Tick makes it -123
    let seed = file.seed;
    // gw_Replay_ApplyMatch returns r.seed as the match's RNG seed: the Game Start block's Random Seed
    pl.r.seed = seed;
    // A 3.x file whose Gecko list lacks UCF 0.84's 1.0 cardinals (C2 8006B460, Fighter_procInput+0x750) carries the
    // 0.7x UCF set (also no SDI/shield SDI/extended shield drop/DBOOC codes): run its UCF ports as 0.73 (slpfuzz pilot:
    // all 9 such files diverged on a 0.9875 stick dash taken as 1.0)
    let no_card = !file.gecko.is_empty() && !slp::gecko_has(&file.gecko, 0x8006_B460);
    // SLPCHECK_UCF07=card: only drop the 1.0 cardinals, keep the rest of 0.84; =off: ignore the list (old behaviour)
    match std::env::var("SLPCHECK_UCF07").as_deref() {
        Ok("off") => {}
        Ok("card") => pl.r.no_ucf_cardinals = no_card,
        _ => {
            pl.r.ucf_073_list = no_card;
            pl.r.ucf08_dashback = no_card && slp::ucf08_dashback_code(&file.gecko);
        }
    }
    // The 0.7x list's tumble code (C2 800908F4, ftCo_DamageFall_IASA+0xCC, 23 lines) is UCF 0.84's tumble rule (timer 1
    // counts when |prev x| < x210 and the raw x moved > 75 over two polls) reading the HSD pad queue (804C1F78, entries
    // qnum-1 and qnum-3) instead of UCF's own history: one poll per frame, so the same raw values. Answer 84 to the
    // tumble check only (the rest of the 0.7x set stays 0.73).
    unsafe {
        use melee_fighter::tu::ftCo_DamageFall::ext::hook as dfh;
        let on = no_card && slp::gecko_has(&file.gecko, 0x8009_08F4) && std::env::var("SLPCHECK_UCF07").is_err();
        dfh::Replay_UcfVersion = if on { Some(|p| match unsafe { crate::r_in() }.ucf_version(p) { 73 => 84, v => v }) } else { None };
        UCF07_TUMBLE = on;
    }
    // The engine's seam answers 0 for Replay_ApplyMatch (the RNG was zeroed at the match start); answer the file's seed.
    arm_match_start(seed, file.info.as_ref().filter(|g| g.item_spawn() >= 0).map(|g| g.item_mask()));
    // SAFETY: single-threaded start-up, before the engine reads them.
    unsafe {
        std::env::set_var("MELEE_TEST_SEED", seed.to_string());
        if std::env::var_os("MELEE_ENGINE_PRE_DRAWS").is_none() {
            // the console's stage load draws once more for the stages with several BGM tracks (Pokemon Stadium, Battlefield,
            // Final Destination): measured on 125 replays, the engine is exactly one draw short before the first pre-frame there
            let pre = if matches!(sm.stage, 3 | 31 | 32) { "1" } else { "0" };
            std::env::set_var("MELEE_ENGINE_PRE_DRAWS", pre);
        }
        // A port recorded with the UCF dashback word (1) played on a console running Slippi's UCF 0.84 codes, which include
        // the DBOOC SquatRv fix (m-ex `ucf_dbooc_squatrv_fix`, ftCo_SquatRv_CheckInput): 325cee5d, Fox's crouch held at
        // (0.7875, -0.6125) on the first frame of a turn stays SquatWait on the console (Dolphin oracle and Post-Frame).
        // Not Slippi 1.x (2019): that era's UCF was 0.7x, before the 0.8 DBOOC fix; its replays (Gang-Steals 1.7.1) go
        // Squat -> SquatRv where the fix holds SquatWait (action 41 on the console, 40 with the fix).
        let ucf = file.version[0] >= 2 && (file.gecko.is_empty() || slp::gecko_has(&file.gecko, 0x800D_65EC)) && file.info.as_ref().is_some_and(|g| (0..4).any(|i| g.player(i).ptype < 2 && file.dashback[i] == 1));
        if ucf && std::env::var_os("MELEE_MEX").is_none() {
            std::env::set_var("MELEE_MEX", "ucf_dbooc_squatrv_fix");
        }
    }
    // our own export says which codes its match ran (`gameplayCodes`): without Neutral Spawn the fighters stood on the
    // stage's spawn joints, so the replay is played that way too (Battlefield and Dream Land move port 1 otherwise)
    crate::apply_recorded_spawn(&data);
    // SLPCHECK_VANILLA_SPAWN=1: no Slippi Neutral Spawn at all (as if the replay were not one)
    if std::env::var_os("SLPCHECK_VANILLA_SPAWN").is_none() {
        crate::replay_modes_active(file.version[0] as i32 * 10000 + file.version[1] as i32 * 100 + file.version[2] as i32);
    }
    // the replay's own widescreen camera code (if its Gecko list has one) changes the logic's off-screen test
    // the sim view this port's export recorded (metadata `simView`); a console replay names none (the fixed C view)
    crate::slp_export::apply_sim_view(&data);
    let ws = slp::widescreen_code(&file.gecko);
    melee_core::codes::set_replay_widescreen(ws.map(|w| (w.left, w.right, w.num, w.den)));
    // Slippi's "Disable Wobbling" (C2 800DB880 / C2 800DBBD4, CaptureWait/CaptureDamage, with C2 8008F090): the 4th Ice Climbers
    // hit on the grabbed fighter breaks the grab. slpfuzz5: every Ice Climbers file in the keep set carries it and diverged on the
    // break (CaptureCut on the console, CaptureDamage in the engine). SLPCHECK_WOBBLE=off: leave it out.
    if slp::gecko_has(&file.gecko, 0x800D_B880) && std::env::var("SLPCHECK_WOBBLE").as_deref() != Ok("off") {
        melee_core::codes::enable(melee_core::codes::NO_WOBBLE);
    }
    melee_core::codes::set_ps_camera_independent_monitor(slp::ps_camera_independent_monitor_code(&file.gecko));
    melee_core::codes::set_ps_preload_transformations(slp::ps_preload_transformations(&file));
    melee_core::codes::set_ps_freeze_at_entry(slp::ps_freeze_at_entry_code(&file.gecko));
    // SLPCHECK_SLIPPI_STAGE=off: run without the Castle wind / Kongo log / Stadium file hooks of the list
    melee_core::codes::set_slippi_stage(if std::env::var("SLPCHECK_SLIPPI_STAGE").as_deref() == Ok("off") { 0 } else { slp::slippi_stage_word(&file.gecko) });
    // our own export's recorded codes (no Gecko list says them)
    crate::apply_recorded_codes(&data, file.major_scene == 8);
    if let Some(w) = ws {
        sm.notes = format!("{}{}widescreen code {}..{} x{}/{}", sm.notes, if sm.notes.is_empty() { "" } else { "; " }, w.left, w.right, w.num, w.den);
    }
    // `--time` (or SLPCHECK_TIME=1): per-frame sim timing (thread CPU cycles and wall), summary below the status; `--time-csv FILE`
    // writes every frame. `--render`: also draw each frame offscreen (melee_gx, no window, no readback, no pacing) and time that.
    // Off: nothing below runs (no clock reads, no allocation). The replay's comparison is outside the timed span.
    let want_render = args.iter().any(|a| a == "--render");
    let want_time = want_render || args.iter().any(|a| a == "--time") || std::env::var_os("SLPCHECK_TIME").is_some_and(|v| v != "0");
    // SAFETY: single-threaded start-up, before the engine reads it.
    if want_render {
        unsafe { melee_engine::engine::RENDER = true };
    }
    let mut timer = want_time.then(|| crate::frametime::FrameTimes::new(get("--time-csv").as_deref(), want_render));
    let booted = crate::engine_disc(&iso).and_then(|disc| melee_engine::Engine::boot_vs(disc, 64 << 20, melee_platform::PadSystem::headless(), conv.scn.clone()));
    let mut e = match booted {
        Ok(e) => e,
        Err(er) => {
            sm.status = format!("boot-error: {}", er.replace(&iso, "<disc>"));
            return finish(args, &name, &sm);
        }
    };
    crate::install_replay(pl);
    install_capture(file.version[0] < 3);
    // UCF's own raw history is only pushed with the 1.0 cardinals on: the 0.7x tumble check reads the pad queue's raw x
    // from the replay. Set after the engine boot: `melee_link::install` (Engine::boot_vs) links this hook to the fighter's
    // own `ftUcf_PadRaw` and overwrote the earlier assignment, so the check saw a zero stick move and never left tumble
    // (Lunar set: DamageFall/DamageFly where the console went to Fall).
    if unsafe { UCF07_TUMBLE } {
        unsafe { melee_fighter::tu::ftCo_DamageFall::ext::hook::ftUcf_PadRaw = Some(|p, w, b| unsafe { crate::r_in() }.raw_stick_back(p, w, b)) };
    }
    unsafe { RESEED_PRE = !args.iter().any(|a| a == "--no-pre-reseed"); SEED_PROBE = std::env::var_os("SLPCHECK_SEEDS").is_some(); SEED_FIRST = None; FS_OFFSET = 0 };
    let ports: Vec<usize> = (0..4).filter(|&i| conv.scn.players[i].is_some()).collect();
    let posts: Vec<Vec<Option<slp::Post>>> = (0..4).map(|p| if ports.contains(&p) { file.post_by_port(p) } else { Vec::new() }).collect();
    let max_ticks: usize = get("--frames").and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
    let play_seeds = args.iter().any(|a| a == "--play-seeds");
    let dump = std::env::var_os("SLPCHECK_DUMP").is_some();
    let mut first: Option<First> = None;
    let mut per_field: [Option<i32>; 12] = [None; 12];
    let mut compared = 0i64;
    let mut last_frame = file.first_frame - 1;
    let mut panic_msg: Option<String> = None;
    // the Dolphin oracle's comparison outputs (notes/dolphin-oracle.md): `--nhv1-out CSV` the NHV1 rows
    // (frame = slippi frame + 123), `--wide-out TXT [--wide]` every named Fighter/Item field per frame
    // (+ game_camera and stage_info with --wide), the same lines `melee dolphin-wide` writes
    let mut nh_csv = get("--nhv1-out").and_then(|p| std::fs::File::create(p).ok());
    if let Some(f) = nh_csv.as_mut() {
        use std::io::Write;
        let _ = f.write_all(b"frame,hash,seed,items,itemsum,s0,s1,s2,s3,s4,s5,s6,s7,s8,s9,s10,s11\n");
    }
    // `--slippi-checksum-out TXT`: Slippi online's desync checksum (slippi-online-patches.md 2.2) of the state after
    // each frame, "<slippi frame> <checksum hex>" (read-only; the online mode itself stays off)
    let mut slc_out = get("--slippi-checksum-out").and_then(|p| std::fs::File::create(p).ok().map(std::io::BufWriter::new));
    let mut wide_out = get("--wide-out").and_then(|p| std::fs::File::create(p).ok().map(std::io::BufWriter::new));
    let wide_all = args.iter().any(|a| a == "--wide");
    // `--wide-from F --wide-to F`: only those slippi frames (a whole match is ~2 GB of lines)
    let wide_from: i32 = get("--wide-from").and_then(|v| v.parse().ok()).unwrap_or(i32::MIN);
    let wide_to: i32 = get("--wide-to").and_then(|v| v.parse().ok()).unwrap_or(i32::MAX);
    let mut rend: Option<melee_gx::render::Renderer> = None;
    let mut dropper: Option<std::sync::mpsc::Sender<Vec<melee_gx::draw::DrawCmd>>> = None;
    let gx_bench: Option<usize> = get("--gx-bench").and_then(|v| v.parse().ok());
    let mut hash_out = get("--render-hash").and_then(|p| std::fs::File::create(p).ok()).map(std::io::BufWriter::new);
    if want_render {
        match melee_gx::render::Renderer::new(640, 480) {
            Ok(mut r) => {
                if let Some(sc) = get("--render-scale").and_then(|v| v.parse::<u32>().ok()) {
                    r.set_scale(sc.clamp(1, melee_gx::render::Renderer::MAX_SCALE));
                }
                // GX decode and draw packing on their own thread, as play.rs / retail_flow.rs do for a rendered match (the
                // FIFO decode in GXCopyDisp was over half of the timed tick: ~0.6 ms of the 1.4). Render-only: no game code
                // reads the decoded state, and slpcheck never snapshots the arena (the frames may hold its blocks).
                // wait_frame: the render span takes exactly this tick's frame. MELEE_GX_SYNC=1 keeps decoding in the tick.
                if std::env::var_os("MELEE_GX_SYNC").is_none() {
                    let sh = melee_engine::gxbridge::shim();
                    sh.gx.enable_async(melee_engine::arena::mark_foreign_thread);
                    sh.gx.set_pipe_factory(r.pipe_factory());
                    sh.wait_frame = true;
                }
                rend = Some(r);
            }
            Err(er) => {
                sm.status = format!("boot-error: renderer: {er}");
                return finish(args, &name, &sm);
            }
        }
    }
    let nudge = Nudge::from_env();
    crate::prof::set_gated(std::env::var_os("MELEE_SAMPLE_GATE").is_some_and(|v| v != "0"));
    melee_engine::nantrap::install();
    // a shipped build stops at a panic (panic = "abort"): the row for this file is written from the hook first, as
    // the catch below writes it in an unwinding (test) build, so a batch still gets one row per file
    if cfg!(panic = "abort") {
        let (a, n, base, disc) = (args.to_vec(), name.clone(), sm.clone(), iso.clone());
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let f = LAST_FRAME.load(std::sync::atomic::Ordering::Relaxed);
            let mut snap = base.clone();
            snap.last_frame = f;
            snap.status = format!("panic@{}", f + 1);
            let m = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into());
            snap.panic = m.replace(&disc, "<disc>");
            let _ = finish(&a, &n, &snap);
            prev(info);
        }));
    }
    LAST_FRAME.store(last_frame, std::sync::atomic::Ordering::Relaxed);
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut ticks = 0usize;
        loop {
            if ticks >= max_ticks {
                break;
            }
            let t_a = timer.as_ref().map(|_| crate::frametime::mark());
            let pl = unsafe { crate::r_in() };
            pl.tick();
            let fr = pl.frame();
            #[cfg(feature = "disc")]
            melee_core::disc::set_frame(fr + 123); // the NHV1 CSV frame
            // the next tick runs frame fr + 1: calltrace frames are replay frames (MELEE_CT_LIVE_FROM)
            melee_core::ct::begin_frame(fr as i64 + 1);
            if fr > file.last_frame {
                break;
            }
            // `--gx-bench N`: capture the decode thread's jobs for N frames from match frame 300 on (melee_gx::gxbench)
            if fr == 300 {
                if let Some(n) = gx_bench {
                    melee_gx::gxbench::capture(n);
                }
            }
            let sd = pl.resync_seed();
            if std::env::var_os("SLPCHECK_SEEDLOG").is_some() {
                if fr == -123 { let rec0 = pl.input(ports[0] as i32, false).map(|i| i.seed).unwrap_or(0); let mut x = seed; let mut k = -1i32; for i in 0..100000 { if x == rec0 { k = i; break; } x = x.wrapping_mul(214013).wrapping_add(2531011); } unsafe { SEEDLOG_LAST = seed; } eprintln!("SEEDLOG-START game_seed={seed:08x} first_pre_rec={rec0:08x} steps={k}"); }
            unsafe { eprintln!("SEEDLOG-FS f{fr} sd={sd:08x} cur={:08x} last={SEEDLOG_LAST:08x}", *melee_runtime::tu::random::HSD_RandCurrentSeed(melee_runtime::tu::random::global::state())); }
            }
            // Slippi online (Game Start scene 8) forces the Frame Start seed at the start of every frame on the console
            // (the recorded Pre-Frame seeds equal it); a console/tournament recording does not (SLPCHECK_FS_RESYNC=1 forces it)
            // Online: the console forces a seed of the Frame Start form (game seed + n * 0x10000) at the start of the frame, then
            // draws k times before the first fighter's Pre-Frame point. The Frame Start event's n can be off by whole frames late in a
            // match (Game_20251031T213206: +288 from f~7600), and stage procs that draw before the fighters (Yoshi's Story) then pick
            // wrong values. The forced value is recovered from the recorded Pre-Frame seed by stepping the LCG back (up to 64 draws)
            // to the nearest value with the Frame Start low half, the frame offset kept from frame to frame.
            let pre = ports.iter().find_map(|&p| pl.input(p as i32, false).map(|i| i.seed).filter(|&s| s != 0));
            if play_seeds {
                // `--play-seeds`: the seed every frame as `play --replay` / `golden --slp` / `clip` force it
                // (slp_play::replay_frame), so this check covers their playback too
                let ps = pl.playback_seed();
                if ps != 0 {
                    melee_runtime::tu::random::global::state().set_logic_seed(ps);
                }
            } else if pl.r.online && sd != 0 && !pl.r.fs_forced {
                let forced = pre.and_then(|rec| online_forced_seed(rec, sd, unsafe { &mut FS_OFFSET })).unwrap_or(sd.wrapping_add(unsafe { FS_OFFSET }));
                if std::env::var_os("SLPCHECK_PREDBG").is_some() && forced != sd { eprintln!("PREDBG f{fr} sd={sd:08x} forced={forced:08x}"); }
                melee_runtime::tu::random::global::state().set_logic_seed(forced);
            } else if sd != 0 && (pl.r.online || std::env::var_os("SLPCHECK_FS_RESYNC").is_some()) {
                melee_runtime::tu::random::global::state().set_logic_seed(sd);
            }
            unsafe { CAP = [None; 4] };
            melee_core::fptrace::set_frame(fr); // the fptrace build's frame filter (notes/semantics.md)
            // The game's own pad reads (HSD_PadCopyStatus: a team player out of stocks steals one with START, fn_8016B918)
            // see the recorded controllers too: physical buttons, raw sticks and analog triggers of this frame's Pre-Frame.
            // The fighters keep reading the replay through the Replay_* seams. SLPCHECK_NO_PADS=1: the old empty pads.
            if std::env::var_os("SLPCHECK_NO_PADS").is_none() {
                let mut pads = [melee_types::PADStatus::zeroed(); 4];
                for (p, st) in pads.iter_mut().enumerate() {
                    match pl.input(p as i32, false) {
                        Some(i) if i.present => {
                            st.button = if i.physical_complete { i.physical_buttons } else { (i.buttons & 0x1F7F) as u16 };
                            st.stickX = i.raw[0];
                            st.stickY = i.raw[1];
                            st.substickX = i.raw[2];
                            st.substickY = i.raw[3];
                            st.triggerLeft = (i.physical_l * 255.0) as u8;
                            st.triggerRight = (i.physical_r * 255.0) as u8;
                        }
                        _ => st.err = -1,
                    }
                }
                e.set_pads(Some(pads));
            }
            // MELEE_SAMPLE with MELEE_SAMPLE_GATE=1: the profiler samples the engine tick only (not the replay bookkeeping or the render)
            if let Some(n) = nudge.as_ref() { n.apply(fr); }
            crate::prof::gate(true);
            melee_core::nanwatch::arm();
            let more = e.tick();
            melee_core::nanwatch::end_tick(fr + 1);
            crate::prof::gate(false);
            if !more {
                break;
            }
            if let (Some(t), Some(a)) = (timer.as_mut(), t_a) {
                let b = crate::frametime::mark();
                if let Some(r) = rend.as_mut() {
                    if let Some(f) = melee_engine::gxbridge::take_frame() {
                        if let Some(pk) = melee_engine::gxbridge::shim().gx.packed.take() {
                            r.set_packed(pk);
                        }
                        r.render_frame(&melee_engine::gxbridge::shim().gx.state, &f);
                        // `--render-hash FILE`: the EFB of every rendered frame, read back and hashed (pixel-identity
                        // checks of renderer changes; the readback stalls, so never in a timed run)
                        if let Some(h) = hash_out.as_mut() {
                            use std::io::Write;
                            let px = r.read_color();
                            let mut x = 0xcbf29ce484222325u64;
                            for c in px.chunks_exact(8) {
                                x = (x ^ u64::from_le_bytes(c.try_into().unwrap())).wrapping_mul(0x100000001b3);
                            }
                            let _ = writeln!(h, "{fr} {x:016x}");
                        }
                        // retire the frame as the presenter does (gfx.rs `Presenter::retire`): its Vecs go back to the
                        // decode thread from a helper thread, so this run's costs are play's (not a drop on this
                        // thread and fresh allocations on the decode thread)
                        r.forget(&f);
                        let rc = r.pipe_factory().recycle.clone();
                        let tx = dropper.get_or_insert_with(|| {
                            let (tx, rx) = std::sync::mpsc::channel::<Vec<melee_gx::draw::DrawCmd>>();
                            let _ = std::thread::Builder::new().name("gx frame drop".into()).spawn(move || {
                                while let Ok(v) = rx.recv() {
                                    rc.take_back(v);
                                }
                            });
                            tx
                        });
                        let _ = tx.send(f);
                    }
                }
                t.push(fr, a, b, if rend.is_some() { crate::frametime::mark() } else { b });
            }
            ticks += 1;
            last_frame = fr;
            LAST_FRAME.store(fr, std::sync::atomic::Ordering::Relaxed);
            if let Some(f) = nh_csv.as_mut() {
                use std::io::Write;
                let r = e.neutral_row();
                let mut l = format!("{},{:08X},{:08X},{},{:08X}", fr + 123, r[0], r[1], r[2], r[3]);
                for w in &r[4..16] {
                    l.push_str(&format!(",{w:08X}"));
                }
                l.push('\n');
                let _ = f.write_all(l.as_bytes());
            }
            if let Some(f) = slc_out.as_mut() {
                use std::io::Write;
                // third column: the same checksum over the fighters the replay records (hard_desync.py); fourth: which
                // fighters it covered (bit slot * 2 + entity), so frames where the replay records a different set
                // (e.g. a dead Nana the engine still holds) can be told apart
                // fifth/sixth: the same without Nana (a replay stops recording a dead Nana)
                let (rc, mask) = melee_fighter::slippi_online::checksum_recorded_with_mask(true);
                let (rn, mask_n) = melee_fighter::slippi_online::checksum_recorded_with_mask(false);
                let _ = writeln!(f, "{} {:08X} {:08X} {:02X} {:08X} {:02X}", fr, melee_fighter::slippi_online::checksum(), rc, mask, rn, mask_n);
            }
            if let Some(f) = wide_out.as_mut().filter(|_| fr >= wide_from && fr <= wide_to) {
                use std::io::Write;
                let mut t = String::new();
                crate::dolphin_oracle::engine_frame(&e, fr, wide_all, &mut t);
                let _ = f.write_all(t.as_bytes());
            }
            for &port in &ports {
                let Some(Some(p)) = posts[port].get((fr - file.first_frame) as usize) else { continue };
                let cap = unsafe { CAP[port] };
                let Some(c) = cap else {
                    // no engine fighter reached the trace this frame
                    if first.as_ref().is_none_or(|f| (fr, port) < (f.frame, f.port)) {
                        first = Some(First { frame: fr, port, field: "absent", engine: "none".into(), replay: format!("action {}", p.action) });
                    }
                    continue;
                };
                compared += 1;
                if dump && std::env::var_os("SLPCHECK_ATK").is_some() {
                    eprintln!("ATK f{fr} p{} slp la={} combo={} | eng {:?}", port + 1, p.last_attack, p.combo, c.cand);
                } else if dump {
                    if let Some(i) = unsafe { crate::r_in() }.input(port as i32, false) { eprintln!("PRE f{fr} p{} lx={:?} ly={:?} cx={:?} cy={:?} raw={:?} btn={:x}", port + 1, i.lx, i.ly, i.cx, i.cy, i.raw, i.buttons); }
                    eprintln!("DUMP f{fr} p{} eng x={:?} y={:?} act={} sf={:?} pct={:?} hl={:?} la={} sh={:?} | slp x={:?} y={:?} act={} sf={:?} pct={:?} hl={:?} la={} sh={:?} misc={:?}", port + 1, c.x, c.y, c.action, c.state_frame, c.percent, c.hitlag, c.last_attack, c.shield, p.x, p.y, p.action, p.state_frame, p.percent, p.hitlag, p.last_attack, p.shield, p.misc_as);
                }
                for (k, ev, rv) in compare(&c, p) {
                    if per_field[k].is_none() {
                        per_field[k] = Some(fr);
                    }
                    if first.as_ref().is_none_or(|f| (fr, port) < (f.frame, f.port)) {
                        first = Some(First { frame: fr, port, field: FIELDS[k], engine: ev, replay: rv });
                    }
                }
            }
            // the first divergent frame is the answer; keep going only to fill the per-field table when asked
            if first.is_some() && !dump && timer.is_none() && !args.iter().any(|a| a == "--full") {
                break;
            }
        }
    }));
    // covtest discrimination bits (build_cov.sh): MELEE_DISC_OUT=<file>
    #[cfg(feature = "disc")]
    if let Ok(p) = std::env::var("MELEE_DISC_OUT") {
        let _ = melee_core::disc::dump(&p);
    }
    if let Err(p) = run {
        panic_msg = Some(if let Some(s) = p.downcast_ref::<&str>() { (*s).to_string() } else if let Some(s) = p.downcast_ref::<String>() { s.clone() } else { "panic".into() });
    }
    sm.seed_first = unsafe { SEED_FIRST };
    sm.frames_compared = compared;
    sm.last_frame = last_frame;
    if let Some(m) = panic_msg {
        sm.status = format!("panic@{}", last_frame + 1);
        sm.panic = m.replace(&iso, "<disc>");
    } else {
        sm.status = if first.is_some() { "diverged".into() } else { "match".into() };
    }
    if let Some(f) = &first {
        sm.first = Some(f.clone());
    }
    sm.per_field = per_field;
    if gx_bench.is_some() {
        let sh = melee_engine::gxbridge::shim();
        match sh.gx.bench_run(get("--gx-bench-iters").and_then(|v| v.parse().ok()).unwrap_or(7)) {
            Some((n, it)) => {
                let mut tot: Vec<(f64, f64, f64, f64)> = it.iter().map(|&(p, e, b, _)| (p + e + b, p, e, b)).collect();
                tot.sort_by(|a, b| a.0.total_cmp(&b.0));
                let m = tot[tot.len() / 2];
                println!("TIMING gxbench frames {n} iters {} decode ms/frame median {:.4} (process {:.4} end {:.4} take_back {:.4}) min {:.4} max {:.4}", tot.len(), m.0, m.1, m.2, m.3, tot[0].0, tot[tot.len() - 1].0);
                // the same iterations in the decode thread's own cycles (preemption left out), millions per frame
                let mut cpu: Vec<f64> = it.iter().map(|x| x.3).collect();
                cpu.sort_by(|a, b| a.total_cmp(b));
                println!("TIMING gxbench mcycles/frame median {:.4} min {:.4} max {:.4}", cpu[cpu.len() / 2], cpu[0], cpu[cpu.len() - 1]);
            }
            None => println!("TIMING gxbench: nothing captured"),
        }
    }
    if let Some(t) = timer.as_mut() {
        print!("{}", t.summary());
        if melee_gx::gputime::on() {
            // the last few frames' results are still in the readback ring and are not counted
            drop(rend.take());
            println!("TIMING {}", melee_gx::gputime::summary(&melee_gx::gputime::take_times()));
        }
    }
    finish(args, &name, &sm)
}

fn gecko_hash(g: &[u8]) -> String {
    if g.is_empty() {
        return "none".into();
    }
    let mut h = 0xcbf29ce484222325u64;
    for b in g {
        h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", h as u32)
}

/// The last frame run, for the panic hook's row.
static LAST_FRAME: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

#[derive(Default, Clone)]
struct Summary {
    status: String,
    version: String,
    stage: i32,
    roster: String,
    ucf: String,
    frozen_ps: bool,
    pal: bool,
    gecko_codes: usize,
    gecko_hash: String,
    replay_frames: i32,
    frames_compared: i64,
    last_frame: i32,
    first: Option<First>,
    per_field: [Option<i32>; 12],
    panic: String,
    notes: String,
    seed_first: Option<(i32, i32, u32, u32)>,
}

fn finish(args: &[String], name: &str, s: &Summary) -> std::process::ExitCode {
    #[cfg(feature = "referee")]
    melee_engine::live_referee::report();
    let csvq = |t: &str| t.replace(['\n', '\r', ','], " ");
    let (ff, fp, fl, fe, fr) = match &s.first {
        Some(f) => (f.frame.to_string(), (f.port + 1).to_string(), f.field.to_string(), f.engine.clone(), f.replay.clone()),
        None => (String::new(), String::new(), String::new(), String::new(), String::new()),
    };
    let pf: Vec<String> = s.per_field.iter().map(|v| v.map_or(String::new(), |x| x.to_string())).collect();
    let row = format!(
        "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        name, csvq(&s.status), s.version, s.stage, s.roster, s.ucf, s.frozen_ps as i32, s.pal as i32, s.gecko_codes, s.gecko_hash,
        s.replay_frames, s.frames_compared, s.last_frame, ff, fp, fl, csvq(&fe), csvq(&fr), pf.join(","), csvq(&s.panic), csvq(&s.notes), s.seed_first.map_or(String::new(), |(f, p, e, r)| format!("{f}:p{}:{e:08x}:{r:08x}", p + 1))
    );
    let header = format!(
        "file,status,slippi,stage,roster,ucf_dash_shield,frozen_ps,pal,gecko_codes,gecko_hash,replay_frames,frames_compared,last_frame,first_frame,first_port,first_field,engine_value,replay_value,{},panic,notes,seed_first",
        FIELDS.iter().map(|f| format!("fd_{f}")).collect::<Vec<_>>().join(",")
    );
    if let Some(path) = args.iter().position(|a| a == "--csv").and_then(|i| args.get(i + 1)) {
        use std::io::Write;
        let fresh = std::fs::metadata(path).map_or(true, |m| m.len() == 0);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            if fresh {
                let _ = writeln!(f, "{header}");
            }
            let _ = writeln!(f, "{row}");
        }
    }
    match &s.first {
        Some(f) => println!("SLPCHECK {name} {} first divergence: frame {} port {} field {} engine={} replay={} (compared {} fighter-frames)", s.status, f.frame, f.port + 1, f.field, f.engine, f.replay, s.frames_compared),
        None => println!("SLPCHECK {name} {} (compared {} fighter-frames, last frame {}) {}", s.status, s.frames_compared, s.last_frame, s.panic),
    }
    if s.status == "match" || s.status == "diverged" {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::from(1)
    }
}

/// `SLPCHECK_NUDGE=<frame>:<slot>:<field>:<amount>` (notes/nudge.md): once, before the tick that follows slpcheck frame
/// `<frame>`, change one field of the active fighter in slot `<slot>` (0-based, the checksum's slot order). Fields: `x` `y`
/// (cur_pos and the collision position), `percent`, `kb_vel.x` `kb_vel.y` `self_vel.x` `self_vel.y`. Amount: `16u` = 16 ULPs
/// away from zero (bits +- 16 on the magnitude), `0.01` = that value added. Unset: no hook, no cost. Prints one
/// `NUDGE applied ... old=<bits> new=<bits>` line on stderr (an ULP step on an exact 0 is a denormal: the sweep flags those).
struct Nudge {
    frame: i32,
    slot: i32,
    field: String,
    ulps: Option<i64>,
    add: f32,
    done: std::cell::Cell<bool>,
}

impl Nudge {
    fn from_env() -> Option<Nudge> {
        let v = std::env::var("SLPCHECK_NUDGE").ok()?;
        let p: Vec<&str> = v.split(':').collect();
        if p.len() != 4 {
            eprintln!("slpcheck: SLPCHECK_NUDGE wants frame:slot:field:amount, got {v:?}");
            return None;
        }
        let (ulps, add) = match p[3].strip_suffix('u') {
            Some(n) => (Some(n.parse().ok()?), 0.0),
            None => (None, p[3].parse().ok()?),
        };
        Some(Nudge { frame: p[0].parse().ok()?, slot: p[1].parse().ok()?, field: p[2].to_string(), ulps, add, done: std::cell::Cell::new(false) })
    }

    fn step(&self, v: f32) -> f32 {
        match self.ulps {
            // away from zero for n > 0 (a +1 ULP step on a negative f32 is bits - 1)
            Some(n) => f32::from_bits((v.to_bits() as i64 + if v.is_sign_negative() { -n } else { n }) as u32),
            None => v + self.add,
        }
    }

    fn apply(&self, fr: i32) {
        if self.done.get() || fr != self.frame {
            return;
        }
        let g = melee_fighter::player::get_entity(self.slot);
        if g.is_null() || unsafe { (*g).user_data.is_null() } {
            eprintln!("slpcheck: nudge: no fighter in slot {} at frame {fr}", self.slot);
            return;
        }
        self.done.set(true);
        let fp = unsafe { &mut *((*g).user_data as *mut melee_types::Fighter) };
        let (old, new) = match self.field.as_str() {
            "x" => { let o = fp.cur_pos.x; fp.cur_pos.x = self.step(o); fp.coll_data.cur_pos.x = fp.cur_pos.x; (o, fp.cur_pos.x) }
            "y" => { let o = fp.cur_pos.y; fp.cur_pos.y = self.step(o); fp.coll_data.cur_pos.y = fp.cur_pos.y; (o, fp.cur_pos.y) }
            "percent" => { let o = fp.dmg.x1830_percent; fp.dmg.x1830_percent = self.step(o); (o, fp.dmg.x1830_percent) }
            "kb_vel.x" => { let o = fp.x8c_kb_vel.x; fp.x8c_kb_vel.x = self.step(o); (o, fp.x8c_kb_vel.x) }
            "kb_vel.y" => { let o = fp.x8c_kb_vel.y; fp.x8c_kb_vel.y = self.step(o); (o, fp.x8c_kb_vel.y) }
            "self_vel.x" => { let o = fp.self_vel.x; fp.self_vel.x = self.step(o); (o, fp.self_vel.x) }
            "self_vel.y" => { let o = fp.self_vel.y; fp.self_vel.y = self.step(o); (o, fp.self_vel.y) }
            f => { eprintln!("slpcheck: nudge: unknown field {f}"); return; }
        };
        eprintln!("NUDGE applied frame {fr} slot {} {} old={:08x} new={:08x} act={}", self.slot, self.field, old.to_bits(), new.to_bits(), fp.motion_id);
    }
}

/// The match start of a replay's playback (slpcheck, `play --replay`, `golden --slp`): gmvs asks `Replay_ApplyMatch`
/// for the seed when `Replay_Active()`; the engine's seam answers 0.
/// gmvs only calls Replay_ApplyMatch when Replay_Active(), which slpcheck's seam answered 0 before (answering 1 would
/// also force Neutral Spawn, against SLPCHECK_VANILLA_SPAWN), so the seed was never applied: the fighters were created
/// from whatever the boot left in the RNG instead of the file's seed (the first Frame Start resync comes later). A match
/// started from the character select carries a real seed, so its export diverged (the CSS-started .slp drift,
/// notes/net.md); a direct `--match` start has the same RNG at creation as slpcheck's boot, so it matched without it.
/// Replay_RecordMatch runs right after, before anything draws: the seed is loaded there too.
/// The item-spawn mask (StartMeleeRules.x20) the console played with: the random item spawner picks among the kinds it
/// enables, so a non-full mask (rec_mario9-pikachu9_ps_pokeball: containers + Poke Ball) picked other kinds here (a Box
/// where the console spawned a Capsule at slippi 77). Same point as the seed: before anything spawns.
pub(crate) fn arm_match_start(seed: u32, item_mask: Option<u64>) {
    // SAFETY: single-threaded start-up, before the engine boots.
    unsafe {
        SLP_SEED = seed;
        SLP_ITEM_MASK = item_mask;
        melee_modes::tu::gmvs::ext::hook::Replay_ApplyMatch = Some(|_| unsafe { SLP_SEED });
        melee_modes::tu::gmvs::ext::hook::Replay_RecordMatch = Some(|d, _| unsafe {
            *melee_modes::tu::globals::HSD_RandSeedPtr = SLP_SEED;
            if let Some(m) = SLP_ITEM_MASK {
                (*(d as *mut melee_types::StartMeleeData)).rules.x20 = m;
            }
        });
    }
}
