//! `melee hardening-check [--fuzz-iters N] [--fuzz-seed S] [--fuzz-start I] [--iso DISC]`: the boundary checks of
//! match settings that come from peers and files (one line per group, exit 1 on the first failure), then a
//! deterministic randomised pass over the archive decoder with mutated retail files (needs the disc; skipped without
//! one). The gate runs it; each fuzz case prints its index first, so a stop names the case to run again.

use std::process::ExitCode;

fn check(name: &str, r: Result<String, String>) -> bool {
    match r {
        Ok(m) => {
            println!("ok   {name}: {m}");
            true
        }
        Err(e) => {
            println!("FAIL {name}: {e}");
            false
        }
    }
}

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

fn scenario_cases() -> Result<String, String> {
    use melee_engine::scenario::{checked_ckind, Scenario};
    let p = |s: &str| Scenario::parse(s);
    ensure(p("p1=ck:9/human;p2=ck:2/human;stage=fd").is_ok(), "a legal scene parses")?;
    for bad in ["p1=ck:200/human;stage=fd", "p1=ck:128;stage=fd", "p1=ck:-3;stage=fd", "p1=ck:99999999999;stage=fd", "p1=ck:9/c99999999999;stage=fd", "p1=ck:9/stocks123456;stage=fd"] {
        ensure(p(bad).is_err(), &format!("refused: {bad}"))?;
    }
    let s = p("stage=fd;minutes=-5;seconds=2147483647;stocks=100000").map_err(|e| e.to_string())?;
    ensure(s.time_limit == 99 * 60 && s.rule_minutes == 99 && s.rule_stocks == 99, &format!("clamped rules: {} s, {} min, {} stocks", s.time_limit, s.rule_minutes, s.rule_stocks))?;
    let s = p("stage=fd;seconds=-1").map_err(|e| e.to_string())?;
    ensure(s.time_limit == 0 && s.rule_minutes == 0, "negative seconds clamp to 0")?;
    ensure(checked_ckind(0, 9) == 9 && checked_ckind(0, 0x21) == 0x21 && checked_ckind(0, -1) == -1, "retail kinds pass")?;
    ensure(checked_ckind(0, 0x60) == -1 && checked_ckind(0, 200) == -1 && checked_ckind(0, 0x7F) == -1, "unknown kinds read as empty")?;
    let ext = |s: &str| p(s).map_err(|e| e.to_string()).map(|x| x.check_external());
    ensure(ext("p1=ck:9/c3;p2=ck:2/hu;stage=ext:31")?.is_ok(), "a legal file scene")?;
    ensure(ext("p1=ck:9/c200;stage=ext:31")?.is_err(), "file scene colour 200")?;
    ensure(ext("p1=ck:9/team7;stage=ext:31")?.is_err(), "file scene team 7")?;
    ensure(ext("p1=ck:9;stage=ext:4000")?.is_err(), "file scene stage 4000")?;
    Ok("fighter ids, slot tokens, rules and file scenes".into())
}

fn slippi_cases() -> Result<String, String> {
    use melee_core::slippi_online::{SyncedFighter, SyncedState};
    use melee_net::slippi::Selections;
    let a = Selections { character_id: 0, character_color: 1, is_character_selected: true, player_idx: 0, stage_id: 0x20, is_stage_selected: true, rng_offset: 9, team_id: 0, alt_stage_mode: 0 };
    let b = Selections { character_id: 2, character_color: 0, player_idx: 1, is_stage_selected: false, ..a };
    ensure(crate::slippi_np::online_scene_from(&[a, b], true, None).is_ok(), "a legal pair builds a scene")?;
    for bad in [Selections { character_id: 200, ..b }, Selections { character_id: 26, ..b }, Selections { character_color: 4, ..b }, Selections { team_id: 9, ..b }, Selections { player_idx: 7, ..b }, Selections { is_stage_selected: true, stage_id: 0x0C, ..b }] {
        ensure(crate::slippi_np::online_scene_from(&[a, bad], true, None).is_err(), &format!("refused: {bad:?}"))?;
        ensure(crate::slippi_np::online_scene_from(&[bad, a], true, None).is_err(), &format!("refused on port 1: {bad:?}"))?;
    }
    let mut r = SyncedState { seconds: u32::MAX, ..Default::default() };
    r.fighters[0] = SyncedFighter { stocks: 250, percent: 65000 };
    r.fighters[1] = SyncedFighter { stocks: 0, percent: 10 };
    let (scene, _) = crate::slippi_np::online_scene_from(&[a, b], true, Some(&r))?;
    ensure(scene.contains(";seconds=480") && scene.contains("/stocks4;") && scene.contains("/stocks1;"), &format!("recovery scene clamped: {scene}"))?;
    let sc = melee_engine::scenario::Scenario::parse(&format!("mode=vs;at=match;{scene}")).map_err(|e| e.to_string())?;
    ensure(sc.rule_minutes == 8 && sc.time_limit == 480, "recovery timer within the match")?;
    ensure(SyncedState::from_arg("4294967295;255,65535;4,0;0,0;0,0").is_some_and(|s| s.seconds == 480 && s.fighters[0].stocks == 4 && s.fighters[0].percent == 999), "--recovery-in clamps")?;
    Ok("Direct / Unranked / Ranked / select handoff refuse bad selections; recovery state clamped".into())
}

fn netplay_cases() -> Result<String, String> {
    use crate::play_net::{scenario_of_scene, HostRules};
    let base = melee_net::app::scene::build_scene("ck:0", 0, "ck:2", 0, "ext:32", 4, 8, 0);
    let rules = |r: HostRules| format!("{base}{}", r.encode());
    ensure(scenario_of_scene(&rules(HostRules { stocks: Some(4), time_secs: Some(480), cpus: vec![(20, 9)], ..HostRules::default() })).is_ok(), "legal host rules")?;
    for (what, r) in [
        ("CPU ck 200", HostRules { cpus: vec![(200, 9)], ..HostRules::default() }),
        ("CPU ck 30", HostRules { cpus: vec![(30, 9)], ..HostRules::default() }),
        ("CPU level 12", HostRules { cpus: vec![(2, 12)], ..HostRules::default() }),
        ("stocks 0", HostRules { stocks: Some(0), ..HostRules::default() }),
        ("stocks 5000", HostRules { stocks: Some(5000), ..HostRules::default() }),
        ("time 2^31-1", HostRules { time_secs: Some(i32::MAX), ..HostRules::default() }),
        ("items text", HostRules { items: Some("../x".into()), ..HostRules::default() }),
    ] {
        ensure(scenario_of_scene(&rules(r)).is_err(), &format!("refused: {what}"))?;
    }
    let bad_stocks = melee_net::app::scene::build_scene("ck:0", 0, "ck:2", 0, "ext:32", 1000, 8, 0);
    ensure(scenario_of_scene(&bad_stocks).is_err(), "scene stocks 1000")?;
    let bad_ck = melee_net::app::scene::build_scene("ck:0", 0, "ck:200", 0, "ext:32", 4, 8, 0);
    ensure(scenario_of_scene(&bad_ck).is_err(), "scene fighter 200")?;
    Ok("our host's fighters, CPU seats, stocks, timer and items".into())
}

fn replay_cases() -> Result<String, String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let r = crate::play_net::Replay {
        args: s(&["--stocks", "3", "--audio-wav", "C:/Windows/x.wav", "--mods", "\\\\h\\s", "--relay-url", "wss://x", "--spectate-bind", "0.0.0.0:9", "--items", "high", "--iso", "y.iso", "--record", "z"]),
        ..Default::default()
    };
    let back = crate::play_net::Replay::parse(&r.to_bytes())?;
    let (kept, dropped) = melee_net::validate::replay_args_allowed(&back.args);
    ensure(kept == s(&["--stocks", "3", "--items", "high"]), &format!("kept {kept:?}"))?;
    ensure(dropped.len() == 6, &format!("dropped {dropped:?}"))?;
    crate::set_replay_db_level(Some(1000));
    let hi = unsafe { (melee_fighter::stale::DB_LEVEL, melee_fighter::platform::DB_LEVEL) };
    crate::set_replay_db_level(Some(-7));
    let lo = unsafe { melee_fighter::platform::DB_LEVEL };
    crate::set_replay_db_level(None);
    ensure(hi == (4, 4) && lo == 0, &format!("DbLevel clamps: {hi:?} {lo}"))?;
    Ok("replay and stream options: allow-list only; DbLevel clamped".into())
}

/// The JPEG codec's failure path returns (no unwinding) with the output left alone.
fn jpeg_cases() -> Result<String, String> {
    use melee_runtime::tu::{hsd_3B34 as enc, hsd_3B5C as dec};
    unsafe {
        enc::ext::HSD_803B3344 = Some(enc::write_byte);
        enc::ext::HSD_803B3398 = Some(enc::write_bulk);
        let mut img = vec![0x5A5Au16; 32 * 32];
        let mut out = vec![0i8; 64];
        let n = enc::hsd_803B51C8(img.as_mut_ptr().cast(), 32, 32, out.as_mut_ptr(), 64);
        ensure(n == 0 && !enc::jpeg_failed(), "a full output buffer fails the encode")?;
        let mut big = vec![0i8; 32768];
        let n = enc::hsd_803B51C8(img.as_mut_ptr().cast(), 32, 32, big.as_mut_ptr(), 32768);
        ensure(n > 0, "the same image encodes into a large buffer")?;
        let mut pix = vec![0u16; 32 * 32];
        let m = dec::hsd_803B6BE4(big.as_mut_ptr(), n, pix.as_mut_ptr().cast());
        ensure(m == 32 * 32 * 2, &format!("it decodes ({m})"))?;
        let mut junk = vec![0x11i8; 300];
        ensure(dec::hsd_803B6BE4(junk.as_mut_ptr(), 300, pix.as_mut_ptr().cast()) == 0, "garbage fails to decode")?;
    }
    Ok("encode overflow and bad input fail cleanly".into())
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Mutated retail archives through `DatArchive::parse` (which must answer Ok or Err, never stop) and, when it
/// accepts the file, through `archive::decode` with every root type the file has (prepare mode: no game state
/// written).
fn fuzz_archives(args: &[String]) -> Result<String, String> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let iters: usize = get("--fuzz-iters").and_then(|v| v.parse().ok()).unwrap_or(400);
    let seed: u64 = get("--fuzz-seed").and_then(|v| v.parse().ok()).unwrap_or(0x5EED_1234_ABCD_0001);
    let start: usize = get("--fuzz-start").and_then(|v| v.parse().ok()).unwrap_or(0);
    let Ok(iso) = crate::iso_path(args) else { return Ok("skipped (no disc)".into()) };
    let mut disc = melee_engine::gcm::Gcm::open(&iso).map_err(|e| format!("disc: {e}"))?;
    const FILES: [&str; 7] = ["PlFx.dat", "PlFxNr.dat", "PlCa.dat", "GrNLa.dat", "GrNBa.dat", "ItCo.dat", "EfCoData.dat"];
    let mut base = Vec::new();
    for f in FILES {
        base.push((f, disc.read(f).map_err(|e| format!("{f}: {e}"))?));
    }
    let h = melee_engine::Host::boot(disc, 256 << 20)?;
    melee_engine::install();
    melee_link::install_retail();
    let cap = base.iter().map(|b| b.1.len()).max().unwrap_or(0) + 64;
    let lo = h.os.init_alloc(h.os.arena_lo(), h.os.arena_hi(), 4);
    let heap = h.os.create_heap(lo, h.os.arena_hi());
    let buf = h.os.alloc_from_heap(heap, cap as u32) as *mut u8;
    if buf.is_null() {
        return Err("no buffer below 4 GiB".into());
    }
    let mut rng = Rng(seed | 1);
    let (mut parsed, mut rejected) = (0usize, 0usize);
    let t0 = std::time::Instant::now();
    for i in 0..iters {
        let (name, orig) = &base[rng.below(base.len())];
        let mut b = orig.clone();
        let len = b.len();
        let muts = 1 + rng.below(8);
        for _ in 0..muts {
            match rng.below(4) {
                // one byte anywhere past the size word
                0 => {
                    let at = 4 + rng.below(len - 4);
                    b[at] = rng.next() as u8;
                }
                // a word in the data section set to an edge value
                1 | 2 => {
                    let at = (0x20 + rng.below(len - 0x24)) & !3;
                    let v = [0u32, u32::MAX, 0x7FFF_FFFF, 0x8000_0000, 1 + rng.below(64) as u32, rng.next() as u32, (len as u32).wrapping_sub(0x20), 0xFFFF][rng.below(8)];
                    b[at..at + 4].copy_from_slice(&v.to_be_bytes());
                }
                // a halfword (counts and indices are often u16)
                _ => {
                    let at = (0x20 + rng.below(len - 0x22)) & !1;
                    let v = [0u16, u16::MAX, 0x7FFF, 0x8000, rng.next() as u16][rng.below(5)];
                    b[at..at + 2].copy_from_slice(&v.to_be_bytes());
                }
            }
        }
        if i < start {
            continue;
        }
        if melee_runtime::dat::DatArchive::parse(&b).is_err() {
            rejected += 1;
            continue;
        }
        parsed += 1;
        eprintln!("fuzz case {i}: {name} ({muts} mutations)");
        unsafe {
            core::ptr::copy_nonoverlapping(b.as_ptr(), buf, len);
            melee_engine::dat_custom::begin_prepare(0, -1);
            let d = melee_engine::archive::decode(buf, len);
            let _ = melee_engine::dat_custom::end_prepare();
            drop(d);
        }
    }
    Ok(format!("{iters} cases from seed {seed:#x}: {parsed} decoded, {rejected} refused by the parser, {:.1} s", t0.elapsed().as_secs_f32()))
}

/// `--fuzz-supervise`: run the fuzz pass in child processes, and when one stops, note its case and the reason and go on
/// from the next case (a shipped build stops at the first panic). Exploration only; the gate runs the plain pass.
fn fuzz_supervised(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let iters: usize = get("--fuzz-iters").and_then(|v| v.parse().ok()).unwrap_or(400);
    let mut start: usize = get("--fuzz-start").and_then(|v| v.parse().ok()).unwrap_or(0);
    let exe = std::env::current_exe().expect("exe");
    let mut findings: Vec<(usize, String)> = Vec::new();
    while start < iters && findings.len() < 200 {
        let mut a: Vec<String> = args.iter().filter(|x| *x != "--fuzz-supervise").cloned().collect();
        if let Some(i) = a.iter().position(|x| x == "--fuzz-start") {
            a.drain(i..i + 2);
        }
        a.extend(["--fuzz-only".into(), "--fuzz-start".into(), start.to_string()]);
        let out = match std::process::Command::new(&exe).args(&a).output() {
            Ok(o) => o,
            Err(e) => {
                println!("FAIL fuzz: spawn: {e}");
                return ExitCode::FAILURE;
            }
        };
        if out.status.success() {
            break;
        }
        let err = String::from_utf8_lossy(&out.stderr);
        let case = err.lines().filter_map(|l| l.strip_prefix("fuzz case ")).last().and_then(|l| l.split(':').next()).and_then(|n| n.parse::<usize>().ok());
        let why = err.lines().skip_while(|l| !l.contains("panicked at")).take(2).collect::<Vec<_>>().join(" | ");
        let why = if why.is_empty() { format!("exit {:?}: {}", out.status.code(), err.lines().rev().filter(|l| !l.starts_with("fuzz case")).take(6).collect::<Vec<_>>().join(" | ")) } else { why };
        let Some(c) = case else {
            println!("FAIL fuzz: child stopped before a case: {why}");
            return ExitCode::FAILURE;
        };
        println!("finding: case {c}: {} | {why}", err.lines().filter(|l| l.starts_with("fuzz case")).last().unwrap_or(""));
        findings.push((c, why));
        start = c + 1;
    }
    println!("fuzz supervise: {} findings in {iters} cases", findings.len());
    ExitCode::SUCCESS
}

pub fn run(args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "--fuzz-supervise") {
        return fuzz_supervised(args);
    }
    if args.iter().any(|a| a == "--fuzz-only") {
        return if check("archive fuzz", fuzz_archives(args)) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let mut ok = true;
    ok &= check("validate", melee_net::validate::self_check().map(|n| format!("{n} selection / rules / replay-option / clamp cases")));
    ok &= check("scenario", scenario_cases());
    ok &= check("slippi", slippi_cases());
    ok &= check("netplay", netplay_cases());
    ok &= check("replay", replay_cases());
    ok &= check("jpeg", jpeg_cases());
    ok &= check("archive fuzz", fuzz_archives(args));
    println!("{}", if ok { "HARDENING OK" } else { "HARDENING FAILED" });
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
