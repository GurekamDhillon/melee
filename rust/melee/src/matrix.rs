//! `melee matrix` (feature `referee`, never in a release build): the DOL referee's move matrix (notes/referee.md 10.18).
//!
//! One process per attacker: for each stage of `--stage` (a list), a headless 4-player VS match (the attacker in port 1,
//! three victims; the first stage boots, the next ones are `Engine::next_vs`).
//! The fighters are placed (the only direct writes besides the victims' percent: position, facing, then the game's own
//! Fall and a collision reset, all before the snapshot, with the referee paused), settled, and saved as two snapshots
//! (centre stage; at the right ledge with one victim hanging). Then for every move x situation the snapshot is loaded,
//! the victims' percent written, and the case's pads run for its frames with the live referee (MELEE_REFEREE_NATIVE)
//! comparing every hooked function against retail main.dol. A case with a mismatch is written to
//! `<out>/fail/<case>.txt` (the case, its pad script, the referee lines, the rerun command). The whole run is
//! deterministic from the boot, so a case reruns in seconds: `melee matrix ... --case <case>`.
//!
//!   melee matrix --attacker yoshi --stage fd[,bf,..] --out DIR [--victims a,b,c] [--case NAME[,NAME..]]
//!                [--moves m1,m2] [--sits s1,s2] [--other-sits s1,s2] [--frames N] [--iso DISC]
//! Driver and aggregation: tools/rust-port/referee/matrix.py.
//!
//! Env: MELEE_REFEREE_NATIVE=<report> (required: the referee's report file), the referee's other MELEE_REFEREE_* keys.
//! Output: `<out>/cases.tsv` (case, frames, mismatches, functions newly compared, ms) and `fail/`.

use melee_types::PADStatus;
use std::fmt::Write as _;
use std::process::ExitCode;

const A: u16 = 0x0100;
const B: u16 = 0x0200;
const Y: u16 = 0x0800;
const Z: u16 = 0x0010;
const R: u16 = 0x0020;
const DU: u16 = 0x0008;

#[derive(Clone, Copy, Default, PartialEq)]
struct Pad {
    b: u16,
    sx: i8,
    sy: i8,
    cx: i8,
    cy: i8,
    r: u8,
}

/// One input span: frames [from, to) of a case, buttons OR-ed, a nonzero stick / C-stick / trigger overriding.
#[derive(Clone, Copy)]
struct Seg {
    from: u16,
    to: u16,
    p: Pad,
}

fn btn(from: u16, to: u16, b: u16) -> Seg {
    Seg { from, to, p: Pad { b, ..Default::default() } }
}
fn stick(from: u16, to: u16, x: i8, y: i8) -> Seg {
    Seg { from, to, p: Pad { sx: x, sy: y, ..Default::default() } }
}
fn cst(from: u16, to: u16, x: i8, y: i8) -> Seg {
    Seg { from, to, p: Pad { cx: x, cy: y, ..Default::default() } }
}
/// press `b` for 2 frames at each start
fn taps(b: u16, starts: &[u16]) -> Vec<Seg> {
    starts.iter().map(|&s| btn(s, s + 2, b)).collect()
}

fn pad_at(segs: &[Seg], f: u16) -> Pad {
    let mut p = Pad::default();
    for s in segs.iter().filter(|s| f >= s.from && f < s.to) {
        p.b |= s.p.b;
        if s.p.sx != 0 || s.p.sy != 0 {
            p.sx = s.p.sx;
            p.sy = s.p.sy;
        }
        if s.p.cx != 0 || s.p.cy != 0 {
            p.cx = s.p.cx;
            p.cy = s.p.cy;
        }
        p.r = p.r.max(s.p.r);
    }
    p
}

fn status(p: Pad) -> PADStatus {
    let mut st = PADStatus::zeroed();
    st.button = p.b;
    st.stickX = p.sx;
    st.stickY = p.sy;
    st.substickX = p.cx;
    st.substickY = p.cy;
    st.triggerRight = p.r;
    st
}

/// The attacker's moves, facing right (+x). Full stick 127 (the pad layer clamps to 1.0), tilt 45 (0.56).
fn moves() -> Vec<(&'static str, Vec<Seg>)> {
    let mut v: Vec<(&'static str, Vec<Seg>)> = vec![];
    let mut m = |n: &'static str, s: Vec<Seg>| v.push((n, s));
    m("jab", taps(A, &[0]));
    m("jab_combo", taps(A, &[0, 6, 12, 18, 24, 30, 36, 42, 48]));
    m("ftilt", vec![stick(0, 6, 45, 0), btn(3, 5, A)]);
    m("utilt", vec![stick(0, 6, 0, 45), btn(3, 5, A)]);
    m("dtilt", vec![stick(0, 10, 0, -45), btn(5, 7, A)]);
    m("fsmash", vec![cst(0, 2, 127, 0)]);
    m("usmash", vec![cst(0, 2, 0, 127)]);
    m("dsmash", vec![cst(0, 2, 0, -127)]);
    m("fsmash_charge", vec![stick(0, 2, 127, 0), btn(0, 50, A)]);
    m("dash_attack", vec![stick(0, 12, 127, 0), btn(10, 12, A)]);
    m("nair", vec![btn(0, 2, Y), btn(12, 14, A)]);
    m("fair", vec![btn(0, 2, Y), cst(12, 14, 127, 0)]);
    m("bair", vec![btn(0, 2, Y), cst(12, 14, -127, 0)]);
    m("uair", vec![btn(0, 2, Y), cst(12, 14, 0, 127)]);
    m("dair", vec![btn(0, 2, Y), cst(12, 14, 0, -127)]);
    m("nb", taps(B, &[0]));
    m("nb_hold", vec![btn(0, 70, B)]);
    m("nb_mash", taps(B, &[0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80]));
    m("nb_swallow", vec![btn(0, 30, B), stick(40, 44, 0, -127), btn(70, 72, B)]);
    m("nb_item", vec![btn(0, 2, B), stick(38, 42, 127, 0), btn(40, 42, A)]);
    m("sb", vec![stick(0, 4, 127, 0), btn(0, 2, B)]);
    m("sb_follow", vec![stick(0, 4, 127, 0), btn(0, 2, B), stick(16, 20, 127, 0), btn(18, 20, B), stick(34, 38, 127, 0), btn(36, 38, B), stick(52, 56, 127, 0), btn(54, 56, B)]);
    m("sb_hold", vec![stick(0, 4, 127, 0), btn(0, 60, B)]);
    m("ub", vec![stick(0, 4, 0, 127), btn(0, 2, B), stick(4, 40, 60, 60)]);
    m("ub_hold", vec![stick(0, 4, 0, 127), btn(0, 70, B), stick(20, 70, 90, 0)]);
    m("db", vec![stick(0, 4, 0, -127), btn(0, 2, B)]);
    m("db_hold", vec![stick(0, 4, 0, -127), btn(0, 70, B)]);
    m("db_jump", vec![stick(0, 4, 0, -127), btn(0, 2, B), btn(6, 8, Y)]);
    m("db_twice", vec![stick(0, 4, 0, -127), btn(0, 2, B), stick(40, 44, 0, -127), btn(40, 42, B)]);
    m("db_item", vec![stick(0, 4, 0, -127), btn(0, 2, B), stick(48, 52, 127, 0), btn(50, 52, A)]);
    m("air_nb", vec![btn(0, 2, Y), btn(12, 14, B)]);
    m("air_sb", vec![btn(0, 2, Y), stick(12, 16, 127, 0), btn(12, 14, B)]);
    m("air_ub", vec![btn(0, 2, Y), stick(12, 16, 0, 127), btn(12, 14, B), stick(16, 60, 60, 60)]);
    m("air_db", vec![btn(0, 2, Y), stick(12, 16, 0, -127), btn(12, 14, B)]);
    m("recovery_ub", vec![btn(0, 2, Y), btn(14, 16, Y), stick(28, 32, 0, 127), btn(28, 30, B), stick(32, 80, 40, 60)]);
    m("grab_f", vec![btn(0, 2, Z), btn(20, 22, A), btn(32, 34, A), stick(46, 50, 127, 0)]);
    m("grab_b", vec![btn(0, 2, Z), btn(20, 22, A), stick(36, 40, -127, 0)]);
    m("grab_u", vec![btn(0, 2, Z), stick(30, 34, 0, 127)]);
    m("grab_d", vec![btn(0, 2, Z), stick(30, 34, 0, -127)]);
    m("dash_grab", vec![stick(0, 10, 127, 0), btn(8, 10, Z), stick(40, 44, 127, 0)]);
    m("taunt", vec![btn(0, 2, DU)]);
    // the attacker's own defence and the long holds (charge to full, charge cancel, turn while charging, cargo)
    let shield = |from: u16, to: u16| Seg { from, to, p: Pad { b: R, r: 255, ..Default::default() } };
    m("shield", vec![shield(0, 60)]);
    m("roll_f", vec![shield(0, 10), stick(4, 8, 127, 0)]);
    m("spotdodge", vec![shield(0, 10), stick(4, 8, 0, -127)]);
    m("airdodge", vec![btn(0, 2, Y), shield(12, 14), stick(12, 14, 90, -90)]);
    m("nb_full", vec![btn(0, 160, B)]);
    m("nb_cancel", vec![btn(0, 30, B), shield(40, 42)]);
    m("nb_turn", vec![btn(0, 40, B), stick(20, 24, -127, 0)]);
    m("air_nb_hold", vec![btn(0, 2, Y), btn(12, 100, B)]);
    m("cargo", vec![btn(0, 2, Z), stick(20, 24, 127, 0), stick(40, 70, 60, 0), btn(80, 82, Y), stick(110, 114, 127, 0), btn(112, 114, A)]);
    drop(m);
    v
}

/// Victim situations: (name, base snapshot: 0 centre / 1 ledge, percent, the victims' pads).
/// (name, base snapshot: 0 centre / 1 ledge, victims' percent, attacker's percent, the victims' pads)
fn situations() -> Vec<(&'static str, usize, f32, f32, Vec<Seg>)> {
    let shield = vec![Seg { from: 0, to: 400, p: Pad { b: R, r: 255, ..Default::default() } }];
    let air = vec![btn(0, 2, Y), btn(20, 22, Y)];
    vec![
        ("stand_lo", 0, 0.0, 0.0, vec![]),
        ("stand_hi", 0, 120.0, 0.0, vec![]),
        ("shield_lo", 0, 0.0, 0.0, shield.clone()),
        ("shield_hi", 0, 120.0, 0.0, shield),
        ("air_lo", 0, 0.0, 0.0, air.clone()),
        ("air_hi", 0, 120.0, 0.0, air),
        ("ledge_lo", 1, 0.0, 0.0, vec![]),
        ("ledge_hi", 1, 120.0, 0.0, vec![]),
        // the victims jab the attacker (at 80%) through its move: its hit, shield-hit and knockback paths
        ("attacked", 0, 0.0, 80.0, taps(A, &[4, 14, 24, 34, 44, 54, 64, 74, 84, 94])),
    ]
}

unsafe fn fighter(slot: i32, index: i32) -> Option<&'static mut melee_types::Fighter> {
    let g = melee_fighter::player::get_entity_at_index(slot, index);
    if g.is_null() || (*g).user_data.is_null() {
        return None;
    }
    Some(&mut *((*g).user_data as *mut melee_types::Fighter))
}

/// Put a fighter at (x, y) facing `dir`, in the air (the game's own Fall), its collision reset there: it lands by
/// itself over the settle frames. Setup only (the referee is paused).
unsafe fn place(slot: i32, index: i32, x: f32, y: f32, dir: f32) {
    // game code: its allocations belong in the game arena (the snapshot's), as a tick's do
    let _g = melee_engine::arena::GameScope::enter();
    let g = melee_fighter::player::get_entity_at_index(slot, index);
    let Some(fp) = fighter(slot, index) else { return };
    fp.cur_pos.x = x;
    fp.cur_pos.y = y;
    fp.cur_pos.z = 0.0;
    fp.prev_pos = fp.cur_pos;
    fp.self_vel.x = 0.0;
    fp.self_vel.y = 0.0;
    fp.facing_dir = dir;
    melee_fighter::tu::ftCo_Fall::ftCo_Fall_Enter(g);
    let fp = fighter(slot, index).unwrap();
    melee_world::tu::mpcoll::mpColl_80043680(&raw mut fp.coll_data as *mut _, &raw mut fp.cur_pos as *mut _);
}

fn describe(slots: usize) -> String {
    let mut s = String::new();
    for p in 0..slots as i32 {
        for i in 0..2 {
            if let Some(fp) = unsafe { fighter(p, i) } {
                let _ = write!(s, " p{}{}: kind {} motion {} air {} pos ({:.1}, {:.1}) %{};", p + 1, if i == 1 { "b" } else { "" }, fp.kind, fp.motion_id, fp.ground_or_air, fp.cur_pos.x, fp.cur_pos.y, fp.dmg.x1830_percent);
            }
        }
    }
    s
}

fn tick_n(e: &mut melee_engine::Engine, n: usize) -> bool {
    for _ in 0..n {
        e.set_pads(Some([PADStatus::zeroed(); 4]));
        if !e.tick() {
            return false;
        }
    }
    true
}

pub fn matrix(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let list = |k: &str| get(k).map(|v| v.split(',').map(str::to_string).filter(|s| !s.is_empty()).collect::<Vec<_>>());
    let (Some(atk), Some(stage), Some(out)) = (get("--attacker"), get("--stage"), get("--out")) else {
        eprintln!("usage: melee matrix --attacker NAME --stage fd|bf|dl|ys|fod|ps --out DIR [--victims a,b,c] [--case C[,C..]] [--moves m,..] [--sits s,..] [--frames N]");
        return ExitCode::from(2);
    };
    let Some(iso) = get("--iso").or_else(|| std::env::var("GW_ISO_VANILLA").ok()) else {
        eprintln!("melee matrix: no disc (--iso or GW_ISO_VANILLA)");
        return ExitCode::from(2);
    };
    if std::env::var_os("MELEE_REFEREE_NATIVE").is_none() {
        eprintln!("melee matrix: MELEE_REFEREE_NATIVE=<report> is required");
        return ExitCode::from(2);
    }
    let Some(atk_ck) = melee_engine::scenario::ckind_by_name(&atk) else {
        eprintln!("melee matrix: unknown fighter {atk}");
        return ExitCode::from(2);
    };
    let stages: Vec<String> = stage.split(',').map(str::to_string).filter(|s| !s.is_empty()).collect();
    if let Some(bad) = stages.iter().find(|s| melee_engine::scenario::stage_by_name(s).is_none()) {
        eprintln!("melee matrix: unknown stage {bad}");
        return ExitCode::from(2);
    }
    // victims: a light floaty, a heavy, a fast faller (another middleweight when the attacker is one of them)
    let victims = list("--victims").unwrap_or_else(|| {
        let mut v: Vec<String> = ["jigglypuff", "bowser", "fox"].iter().filter(|n| melee_engine::scenario::ckind_by_name(n) != Some(atk_ck)).map(|s| s.to_string()).collect();
        v.push("mario".into());
        v.truncate(3);
        v
    });
    let frames: u16 = get("--frames").and_then(|v| v.parse().ok()).unwrap_or(120);
    let only_case = list("--case");
    // `--after CASE`: skip every case up to and including CASE (resuming a run that crashed in CASE; the driver passes
    // the case `current.txt` named). `--tag T`: the report and cases files are report-T.txt / cases-T.tsv.
    let mut skipping = get("--after");
    let cases_name = get("--tag").map_or("cases.tsv".to_string(), |t| format!("cases-{t}.tsv"));
    let only_moves = list("--moves");
    let only_sits = list("--sits");
    // `--other-sits a,b`: the situations of every stage after the first (the attacker's own code is mostly stage-blind;
    // the first stage runs the full set)
    let other_sits = list("--other-sits");
    let out = std::path::PathBuf::from(out);
    let _ = std::fs::create_dir_all(out.join("fail"));
    // SAFETY: single-threaded start-up, before the engine reads them.
    unsafe {
        std::env::set_var("MELEE_TEST_SEED", "1");
        if std::env::var_os("MELEE_ENGINE_PRE_DRAWS").is_none() {
            std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "0");
        }
    }
    // vanilla on both sides: no Gecko list on the guest image, no codes in the engine
    melee_engine::live_referee::init(&[]);
    if !melee_engine::live_referee::active() {
        eprintln!("melee matrix: the live referee did not start (main.dol / symbols?)");
        return ExitCode::FAILURE;
    }
    melee_engine::live_referee::pause(true);
    let mut tsv = String::from("case\tframes\tmismatches\tnew_compared\tms\n");
    let (mut n_cases, mut n_fail) = (0usize, 0usize);
    let mut prev: std::collections::HashMap<&'static str, u64> = Default::default();
    let t_all = std::time::Instant::now();
    let mut eng: Option<melee_engine::Engine> = None;
    let mut failed_stages: Vec<String> = vec![];
    for (stage_i, stage) in stages.iter().enumerate() {
        let t_boot = std::time::Instant::now();
        let scene = format!(
            "mode=vs;at=match;p1={atk}/human;p2={}/human;p3={}/human;p4={}/human;stage={stage};match=stock;stocks=4;minutes=8;items=off",
            victims[0], victims[1], victims[2]
        );
        let scn = match melee_engine::scenario::Scenario::parse(&scene) {
            Ok(s) => s,
            Err(er) => {
                eprintln!("melee matrix: {er}");
                failed_stages.push(stage.clone());
                continue;
            }
        };
        // the first stage boots; the next ones are the next VS match in the same process (Engine::next_vs, as a rematch)
        let booted = if let Some(e) = eng.as_mut() {
            e.next_vs(scn)
        } else {
            match crate::engine_disc(&iso).and_then(|d| melee_engine::Engine::boot_vs(d, 64 << 20, melee_platform::PadSystem::headless(), scn)) {
                Ok(e) => {
                    eng = Some(e);
                    melee_engine::nantrap::install();
                    Ok(())
                }
                Err(er) => Err(er),
            }
        };
        if let Err(er) = booted {
            eprintln!("melee matrix: boot {stage}: {}", er.replace(&iso, "<disc>"));
            failed_stages.push(stage.clone());
            continue;
        }
        let e = eng.as_mut().unwrap();
        // the countdown (the fighters act from frame 123 of the scene)
        if !tick_n(e, 130) {
            eprintln!("melee matrix: {stage}: the scene ended during the countdown");
            failed_stages.push(stage.clone());
            continue;
        }
        let ics = atk_ck == 14;
        unsafe {
            place(0, 0, 0.0, 10.0, 1.0);
            if ics {
                place(0, 1, -6.0, 10.0, 1.0);
            }
            place(1, 0, 14.0, 10.0, -1.0);
            place(2, 0, 32.0, 10.0, -1.0);
            place(3, 0, -16.0, 10.0, 1.0);
        }
        tick_n(e, 60);
        println!("matrix: centre:{}", describe(4));
        // MELEE_MATRIX_NOSNAP=1 (debugging the harness): no snapshot, the cases run one after another from the live state
        let base = std::env::var_os("MELEE_MATRIX_NOSNAP").is_none().then(melee_engine::snapshot::Base::capture);
        let centre = (base.as_ref().map(|b| b.save()), e.frames);
        // the right ledge of the attacker's floor run
        let mut ledge = melee_types::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
        unsafe {
            let _g = melee_engine::arena::GameScope::enter();
            let fp = fighter(0, 0).unwrap();
            melee_world::tu::mplib::mpLib_80053DA4_Floor(fp.coll_data.floor.index, &raw mut ledge as *mut _);
        }
        // Dream Land's and Pokemon Stadium's main floor is several floor runs (the walk stopped at x 45 and 70): their
        // ledge corners as constants (a victim placed there catches the ledge; checked in the setup line below)
        match stage.as_str() {
            "dl" => ledge = melee_types::Vec3 { x: 77.27, y: 0.01, z: 0.0 },
            "ps" => ledge = melee_types::Vec3 { x: 87.75, y: 0.0, z: 0.0 },
            _ => {}
        }
        println!("matrix: right ledge of the main floor ({:.2}, {:.2})", ledge.x, ledge.y);
        // placed again (up to 20 times) until the victim hangs on the ledge: Dream Land's Whispy blows it off when the
        // placement lands in a gust
        for _ in 0..20 {
            unsafe {
                place(0, 0, ledge.x - 25.0, ledge.y + 10.0, 1.0);
                if ics {
                    place(0, 1, ledge.x - 31.0, ledge.y + 10.0, 1.0);
                }
                place(1, 0, ledge.x + 4.0, ledge.y - 8.0, -1.0);
                place(2, 0, ledge.x - 10.0, ledge.y + 10.0, -1.0);
                place(3, 0, ledge.x - 42.0, ledge.y + 10.0, 1.0);
            }
            tick_n(e, 60);
            if unsafe { fighter(1, 0) }.is_some_and(|f| f.motion_id == 253) {
                break;
            }
        }
        println!("matrix: ledge:{}", describe(4));
        let at_ledge = (base.as_ref().map(|b| b.save()), e.frames);
        let snaps = [&centre, &at_ledge];
        eprintln!("matrix: boot and setup {:.1} s", t_boot.elapsed().as_secs_f64());

        let sits = situations();
        for (mname, segs) in moves() {
            if only_moves.as_ref().is_some_and(|o| !o.iter().any(|x| x == mname)) {
                continue;
            }
            for (sname, snap_i, pct, atk_pct, vsegs) in &sits {
                let sits_here = if stage_i > 0 && other_sits.is_some() { &other_sits } else { &only_sits };
            if sits_here.as_ref().is_some_and(|o| !o.iter().any(|x| x == sname)) {
                    continue;
                }
                let case = format!("{atk}-{stage}-{mname}-{sname}");
                if only_case.as_ref().is_some_and(|o| !o.iter().any(|x| *x == case)) {
                    continue;
                }
                if let Some(a) = &skipping {
                    if *a == case {
                        skipping = None;
                    }
                    continue;
                }
                // the case about to run (a crash leaves it here: the driver resumes after it and records it)
                let _ = std::fs::write(out.join("current.txt"), &case);
                let t0 = std::time::Instant::now();
                // a long hold runs past --frames: its release and 40 frames after
                let frames = frames.max(segs.iter().map(|g| g.to).max().unwrap_or(0) + 40);
                let (snap, f0) = snaps[*snap_i];
                if let (Some(b), Some(sn)) = (base.as_ref(), snap.as_ref()) {
                    b.load(sn);
                }
                if base.is_some() {
                    e.frames = *f0;
                }
                e.ended = false;
                let trace = std::env::var_os("MELEE_MATRIX_TRACE").is_some();
                if trace {
                    eprintln!("matrix: case {case} loaded");
                }
                let gs = melee_engine::arena::GameScope::enter();
                for slot in 0..4 {
                    let pct = if slot == 0 { atk_pct } else { pct };
                    melee_fighter::tu::player::Player_SetHUDDamage(slot, *pct as i32);
                    if let Some(fp) = unsafe { fighter(slot, 0) } {
                        fp.dmg.x1830_percent = *pct;
                    }
                }
                drop(gs);
                if trace {
                    eprintln!("matrix: case {case} percent set");
                }
                let _ = melee_engine::live_referee::take_case_log();
                melee_engine::live_referee::set_steplog(std::env::var("MELEE_MATRIX_STEPLOG_CASE").is_ok_and(|c| c == case));
                melee_engine::live_referee::pause(false);
                let mut ran = 0u16;
                let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    for f in 0..frames {
                        let v = status(pad_at(vsegs, f));
                        e.set_pads(Some([status(pad_at(&segs, f)), v, v, v]));
                        if !e.tick() {
                            break;
                        }
                        ran += 1;
                        if trace {
                            eprintln!("matrix: case frame {ran}");
                        }
                    }
                }));
                melee_engine::live_referee::pause(true);
                let mut lines = melee_engine::live_referee::take_case_log();
                if let Err(p) = run {
                    let m = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into());
                    lines.push(format!("P\tpanic at case frame {ran}: {m}"));
                }
                let mut newc = 0;
                for (n, c, _) in melee_engine::live_referee::compared_counts() {
                    if c > 0 && prev.insert(n, c).is_none() {
                        newc += 1;
                    }
                }
                let ms = t0.elapsed().as_millis();
                let _ = writeln!(tsv, "{case}\t{ran}\t{}\t{newc}\t{ms}", lines.len());
                n_cases += 1;
                // a crash (an access violation is not a panic) loses only the cases since the last flush
                if n_cases % 25 == 0 {
                    let _ = std::fs::write(out.join(&cases_name), &tsv);
                    melee_engine::live_referee::report();
                }
                if !lines.is_empty() {
                    n_fail += 1;
                    let mut t = String::new();
                    let _ = writeln!(t, "# matrix case {case}");
                    let _ = writeln!(t, "# rerun: MELEE_REFEREE_NATIVE=<report> [MELEE_REFEREE_LOG=1] melee matrix --attacker {atk} --stage {stage} --victims {} --frames {frames} --out <dir> --case {case}", victims.join(","));
                    let _ = writeln!(t, "# scene: {scene}");
                    let _ = writeln!(t, "# base: {} (snapshot after boot + 130 countdown frames + placement + 60 settle frames{}); victims' percent {pct}", if *snap_i == 0 { "centre" } else { "ledge" }, if *snap_i == 1 { " + ledge placement + 60" } else { "" });
                    let _ = writeln!(t, "# case frames start at engine frame {f0} (referee frame numbers)");
                    let _ = writeln!(t, "# pads: from to port buttons stickX stickY substickX substickY triggerR (frames [from, to), nonzero spans)");
                    for (port, sg) in [("p1", &segs[..]), ("p2-4", &vsegs[..])] {
                        let mut f = 0u16;
                        while f < frames {
                            let p = pad_at(sg, f);
                            let mut g = f + 1;
                            while g < frames && pad_at(sg, g) == p {
                                g += 1;
                            }
                            if p != Pad::default() {
                                let _ = writeln!(t, "{f}	{g}	{port}	{:04X}	{}	{}	{}	{}	{}", p.b, p.sx, p.sy, p.cx, p.cy, p.r);
                            }
                            f = g;
                        }
                    }
                    for l in &lines {
                        let _ = writeln!(t, "{l}");
                    }
                    let _ = std::fs::write(out.join("fail").join(format!("{case}.txt")), t);
                }
            }
        }
    }
    let _ = std::fs::write(out.join(&cases_name), &tsv);
    melee_engine::live_referee::report();
    let _ = std::fs::remove_file(out.join("current.txt"));
    println!("matrix: {atk} {}: {n_cases} cases, {n_fail} with mismatches, {:.1} s{}", stages.join(","), t_all.elapsed().as_secs_f64(), if failed_stages.is_empty() { String::new() } else { format!("; stages not run: {}", failed_stages.join(",")) });
    ExitCode::SUCCESS
}
