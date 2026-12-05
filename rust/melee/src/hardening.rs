//! `melee hardening-check [--fuzz-iters N] [--fuzz-seed S] [--fuzz-start I] [--iso DISC]`: the boundary checks of
//! match settings that come from peers and files (one line per group, exit 1 on the first failure), then a
//! deterministic randomised pass over the archive decoder with mutated retail files (needs the disc; skipped without
//! one), the hand-made archives that used to over-allocate (melee_engine::dat_regress), and short JSON and WebSocket
//! passes. The gate runs it; each fuzz case prints its index first, so a stop names the case to run again.
//!
//! Long runs: `--fuzz-supervise --fuzz-kind dat|json|ws --fuzz-secs S` (child processes, a stop is a finding and the
//! run goes on from the next case); `--retail-sweep` decodes every archive on the disc under the caps. The fuzz
//! passes and the regression cases run with the allocation watch on (main.rs `Hooked`): a single request over 1 GiB
//! stops the process with its size, and each pass reports the largest request it saw and the peak RSS.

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

/// Largest single allocation the fuzz passes and the regression cases may ask for. Every case that used to
/// over-allocate asked for 2 GiB or more; the decoder's own caps stay far under this for the test files.
const ALLOC_LIMIT: usize = 1 << 30;

/// Turn the allocation watch on (main.rs `Hooked`): the largest request is kept, one over `limit` stops the process.
fn watch_on(limit: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    crate::ALLOC_LIMIT.store(limit, Relaxed);
    crate::ALLOC_WATCH.store(true, Relaxed);
}
fn watch_peak() -> usize {
    crate::ALLOC_PEAK.load(std::sync::atomic::Ordering::Relaxed)
}
/// The per-case peak: reset before the code under test runs, so the harness's own buffers (a mutated file's copy,
/// a padded document, the server's frame stream) are not counted.
fn peak_reset() {
    crate::ALLOC_PEAK.store(0, std::sync::atomic::Ordering::Relaxed);
}
/// Peak resident set of this process in KiB (Linux `VmHWM`; 0 elsewhere).
fn peak_rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("VmHWM:").map(|v| v.trim().trim_end_matches("kB").trim().parse().unwrap_or(0))))
        .unwrap_or(0)
}
/// Hang watch for the fuzz passes: each case calls [`case_start`]; a case still running after [`HANG_SECS`] stops
/// the process with a `fuzz case N: HANG` line (the supervisor's finding), instead of spinning out the run.
static CASE_N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
static CASE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const HANG_SECS: u64 = 20;
fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}
fn case_start(n: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    static WATCH: std::sync::Once = std::sync::Once::new();
    CASE_MS.store(now_ms(), Relaxed);
    CASE_N.store(n, Relaxed);
    WATCH.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let n = CASE_N.load(Relaxed);
            if n != usize::MAX && now_ms().saturating_sub(CASE_MS.load(Relaxed)) > HANG_SECS * 1000 && CASE_N.load(Relaxed) == n {
                eprintln!("fuzz case {n}: HANG (still running after {HANG_SECS} s)");
                std::process::abort();
            }
        });
    });
}
fn case_end() {
    CASE_N.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
}
fn mib(n: usize) -> String {
    format!("{:.1} MiB", n as f64 / (1 << 20) as f64)
}

/// The fuzz options: `--fuzz-iters N` (cases), `--fuzz-secs S` (stop after S seconds instead; iters then unbounded),
/// `--fuzz-seed S`, `--fuzz-start I` (skip to case I, the supervisor's restart point).
struct Opts {
    iters: usize,
    secs: Option<f64>,
    seed: u64,
    start: usize,
}
fn opts(args: &[String]) -> Opts {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let secs: Option<f64> = get("--fuzz-secs").and_then(|v| v.parse().ok());
    Opts {
        iters: get("--fuzz-iters").and_then(|v| v.parse().ok()).unwrap_or(if secs.is_some() { usize::MAX } else { 400 }),
        secs,
        seed: get("--fuzz-seed").and_then(|v| v.parse().ok()).unwrap_or(0x5EED_1234_ABCD_0001),
        start: get("--fuzz-start").and_then(|v| v.parse().ok()).unwrap_or(0),
    }
}
impl Opts {
    fn more(&self, i: usize, t0: std::time::Instant) -> bool {
        i < self.iters && self.secs.is_none_or(|s| t0.elapsed().as_secs_f64() < s)
    }
}

/// A buffer below 4 GiB for the archive host (its raw images must be there), on a booted host.
fn host_buffer(cap: usize, h: &mut melee_engine::Host) -> Result<*mut u8, String> {
    let lo = h.os.init_alloc(h.os.arena_lo(), h.os.arena_hi(), 4);
    let heap = h.os.create_heap(lo, h.os.arena_hi());
    let buf = h.os.alloc_from_heap(heap, cap as u32) as *mut u8;
    if buf.is_null() { Err("no buffer below 4 GiB".into()) } else { Ok(buf) }
}

/// The hand-made archives that used to over-allocate or stop the decoder (melee_engine::dat_regress), each through
/// `archive::decode` with the allocation watch on: each must give its outcome, and no request may pass 1 GiB.
fn dat_regressions() -> Result<String, String> {
    use melee_engine::dat_regress::{cases, run, Want};
    let cs = cases();
    let cap = cs.iter().map(|c| c.file.len()).max().unwrap_or(0) + 64;
    let h = match melee_engine::Host::try_get() {
        Some(h) => h,
        None => {
            let h = melee_engine::Host::boot(melee_engine::gcm::Gcm::empty(), 64 << 20)?;
            melee_engine::install();
            melee_link::install_retail();
            h
        }
    };
    let buf = host_buffer(cap, h)?;
    watch_on(ALLOC_LIMIT);
    let mut lines = Vec::new();
    for c in &cs {
        eprintln!("dat regression: {} (was: {})", c.name, c.was);
        let before = watch_peak();
        let (got, why) = unsafe { run(buf, &c.file) };
        ensure(got == c.want, &format!("{}: {got:?}, want {:?} ({why})", c.name, c.want))?;
        lines.push(format!("{} -> {got:?}{}", c.name, if why.is_empty() { String::new() } else { format!(" ({})", why.chars().take(90).collect::<String>()) }));
        let _ = before;
    }
    for l in &lines {
        println!("     {l}");
    }
    Ok(format!("{} hand-made archives, largest allocation {}", cs.len(), mib(watch_peak())))
}

/// Mutated retail archives through `DatArchive::parse` (which must answer Ok or Err, never stop) and, when it
/// accepts the file, through `archive::decode` with every root type the file has (prepare mode: no game state
/// written), which must answer Ok or Err: never stop, never ask for more than [`ALLOC_LIMIT`] at once.
fn fuzz_archives(args: &[String]) -> Result<String, String> {
    let o = opts(args);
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
    let buf = host_buffer(cap, h)?;
    watch_on(ALLOC_LIMIT);
    let mut rng = Rng(o.seed | 1);
    let (mut parsed, mut rejected, mut refused_decode, mut worst) = (0usize, 0usize, 0usize, 0usize);
    let t0 = std::time::Instant::now();
    let mut i = 0usize;
    while o.more(i, t0) {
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
        i += 1;
        if i - 1 < o.start {
            continue;
        }
        let case = i - 1;
        if melee_runtime::dat::DatArchive::parse(&b).is_err() {
            rejected += 1;
            continue;
        }
        parsed += 1;
        eprintln!("fuzz case {case}: {name} ({muts} mutations)");
        case_start(case);
        peak_reset();
        unsafe {
            core::ptr::copy_nonoverlapping(b.as_ptr(), buf, len);
            melee_engine::dat_custom::begin_prepare(0, -1);
            let d = melee_engine::archive::decode(buf, len);
            let _ = melee_engine::dat_custom::end_prepare();
            if d.is_err() {
                refused_decode += 1;
            }
            drop(d);
        }
        worst = worst.max(watch_peak());
        case_end();
    }
    Ok(format!(
        "{i} cases from seed {:#x}: {parsed} decoded ({refused_decode} of them refused by the decoder's caps), {rejected} refused by the parser, {:.1} s; largest allocation by the decoder {}, peak RSS {} KiB",
        o.seed,
        t0.elapsed().as_secs_f32(),
        mib(worst),
        peak_rss_kib()
    ))
}

/// Seed documents for the JSON pass: hand-written in the shape of what each reader takes (no user data).
const JSON_SEEDS: [&str; 6] = [
    r#"{"type":"match","matchId":"m1","isHost":false,"stages":[2,32],"players":[{"uid":"a","port":1,"isLocalPlayer":false,"ipAddress":"127.0.0.1:5000","displayName":"Aé"},{"uid":"b","port":2,"isLocalPlayer":true}]}"#,
    r#"{"name":"Mod","version":"1.0","description":"x","enabled":true,"files":["a.dat","b.usd"],"engine":{"geno":3,"lab":1},"nucleus":{"id":42},"anim_overrides":[{"kind":"fox","file":"x.dat"}]}"#,
    r#"{"id":"geno.demo","fighters":[{"name":"F","base":9,"attrs":{"walk":1.5e0,"run":-2,"list":[1,2,3,[4,[5,{"k":null}]]]}}], // c
      "flags":[true,false,null,],}"#,
    r#"{"a":[1,-2.5,"x\"y",true,null,{"b":"0x13FF"}],"frames":[[0,1,2],[3,4,5]],"tracks":{"0":{"keys":[0.0,1.0e-3,1e308]}}}"#,
    r#"{"status":"ok","result":{"saves":[{"name":"s1","updated":"2026-01-02T03:04:05Z","data":"AAEC"}]},"note":null}"#,
    r#"[{"slug":"a","title":"T","tags":["x"],"size":123456,"deps":[]},{"slug":"b","nested":{"x":{"y":{"z":[[[[]]]]}}}}]"#,
];

/// Every JSON reader that takes text from disk or the network, on one input. None may stop or over-allocate.
fn json_readers(t: &str) -> usize {
    let mut ok = 0;
    ok += melee_net::slippi_mm::Json::parse(t).is_some() as usize;
    ok += crate::cosmetics_import::Json::parse(t).is_ok() as usize;
    ok += melee_platform::yougame_saves::Json::parse(t).is_some() as usize;
    ok += melee_modes::tu::geno_boss_ir::parse_json(t).is_ok() as usize;
    ok += (melee_script::geno::json::Doc::parse(t.as_bytes()).1 >= 0) as usize;
    let _ = melee_data::modreg::json_engine_miss(t.as_bytes());
    let _ = melee_net::slippi_spectate::json_str(t, "type");
    let _ = melee_net::slippi_spectate::json_u64(t, "port");
    ok
}

/// Mutated JSON documents (byte edits, spliced brackets, deep nesting, long runs, oversized inputs) through every
/// JSON reader ([`json_readers`]).
fn fuzz_json(args: &[String]) -> Result<String, String> {
    let o = opts(args);
    watch_on(ALLOC_LIMIT);
    // the caps themselves, once: depth at the limit and past it, and an input over the size cap
    let deep = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
    let lim = melee_core::inlimits::JSON_MAX_DEPTH as usize;
    ensure(json_readers(&deep(lim + 1)) == 0, "nesting past the depth cap is refused by every reader")?;
    ensure(json_readers(&"[".repeat(4 << 20)) == 0, "4M open brackets: refused, no stack overflow")?;
    ensure(json_readers(&format!("\"{}\"", "a".repeat(melee_core::inlimits::JSON_MAX_BYTES))) == 0, "an input over the size cap is refused")?;
    // the peak from here on is the readers' (the probes above built their own 16 MiB / 32 MiB inputs)
    crate::ALLOC_PEAK.store(0, std::sync::atomic::Ordering::Relaxed);
    let mut rng = Rng(o.seed | 1);
    let t0 = std::time::Instant::now();
    let (mut i, mut accepted, mut worst) = (0usize, 0usize, 0usize);
    let toks: [&[u8]; 12] = [b"[", b"]", b"{", b"}", b"\"", b"\\", b":", b",", b"\\u", b"1e999", b"-", b"\xff"];
    while o.more(i, t0) {
        let mut b = JSON_SEEDS[rng.below(JSON_SEEDS.len())].as_bytes().to_vec();
        for _ in 0..1 + rng.below(6) {
            let at = rng.below(b.len() + 1);
            match rng.below(7) {
                0 if !b.is_empty() => {
                    let k = rng.below(b.len());
                    b[k] = rng.next() as u8;
                }
                1 => b.splice(at..at, toks[rng.below(toks.len())].iter().copied()).for_each(drop),
                2 if !b.is_empty() => {
                    let e = (at + 1 + rng.below(16)).min(b.len());
                    b.drain(at.min(e)..e);
                }
                // deep nesting: up to 4x the depth cap, sometimes far past it
                3 => {
                    let n = if rng.below(8) == 0 { 1 + rng.below(1 << 16) } else { 1 + rng.below(4 * lim) };
                    let open = if rng.below(2) == 0 { "[" } else { "{\"k\":" };
                    let close = if open == "[" { "]" } else { "}" };
                    let ins = format!("{}0{}", open.repeat(n), close.repeat(rng.below(n + 1)));
                    b.splice(at..at, ins.bytes()).for_each(drop);
                }
                // a long run of one byte (strings, numbers, whitespace)
                4 => {
                    let c = [b'a', b'9', b' ', b'"', b'\\'][rng.below(5)];
                    b.splice(at..at, std::iter::repeat_n(c, 1 + rng.below(1 << 16))).for_each(drop);
                }
                // a copy of a slice of itself (repeats structure)
                5 if !b.is_empty() => {
                    let s = rng.below(b.len());
                    let e = (s + 1 + rng.below(64)).min(b.len());
                    let piece = b[s..e].to_vec();
                    for _ in 0..1 + rng.below(64) {
                        b.splice(at..at, piece.iter().copied()).for_each(drop);
                    }
                }
                _ => {}
            }
        }
        // rarely: the document padded past the size cap (the harness's own 16 MiB buffer: the peak shows it)
        if rng.below(2000) == 0 {
            b.resize(melee_core::inlimits::JSON_MAX_BYTES + 1 + rng.below(1024), b' ');
        }
        i += 1;
        if i - 1 < o.start {
            continue;
        }
        eprintln!("fuzz case {}: json ({} bytes)", i - 1, b.len());
        let t = String::from_utf8_lossy(&b);
        case_start(i - 1);
        peak_reset();
        accepted += json_readers(&t);
        worst = worst.max(watch_peak());
        case_end();
    }
    Ok(format!(
        "{i} documents from seed {:#x} through 8 readers ({accepted} accepted parses), {:.1} s; largest allocation by the readers {}, peak RSS {} KiB",
        o.seed,
        t0.elapsed().as_secs_f32(),
        mib(worst),
        peak_rss_kib()
    ))
}

/// One random frame for the WebSocket pass: any opcode, FIN or not, masked or not, a length field that may lie
/// (claims up to 2^64 - 1) and a payload of up to 4 KiB, sometimes really longer than the frame cap.
fn ws_frame(rng: &mut Rng, out: &mut Vec<u8>) {
    let op = [1u8, 1, 1, 2, 0, 8, 9, 10, 3, 0xB][rng.below(10)];
    let fin = if rng.below(4) == 0 { 0 } else { 0x80 };
    let masked = rng.below(3) == 0;
    let real = if rng.below(200) == 0 { melee_core::inlimits::WS_MAX_FRAME as usize + 1 + rng.below(1 << 20) } else { rng.below(4096) };
    let claimed: u64 = match rng.below(6) {
        0 => rng.next(),
        1 => u64::MAX - rng.below(16) as u64,
        2 => melee_core::inlimits::WS_MAX_FRAME + 1,
        _ => real as u64,
    };
    out.push(fin | op);
    let m = if masked { 0x80 } else { 0 };
    match (claimed, rng.below(3)) {
        (n, _) if n < 126 => out.push(m | n as u8),
        (n, 0) if n <= 0xFFFF => {
            out.push(m | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        (n, _) => {
            out.push(m | 127);
            out.extend_from_slice(&n.to_be_bytes());
        }
    }
    if masked {
        out.extend_from_slice(&(rng.next() as u32).to_be_bytes());
    }
    let start = out.len();
    out.resize(start + real, 0);
    for b in &mut out[start..] {
        *b = b"ab{}[]\":,0 "[rng.below(11)];
    }
}

/// Random frame streams from a loopback server into `slippi_mm::Ws` (the one WebSocket client: matchmaking,
/// YouGame rooms, live output): `recv_text` must give messages, drop oversized frames with a log line, or end with an
/// error, and never buffer a frame past the cap or stop.
fn fuzz_ws(args: &[String]) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Write};
    let o = opts(args);
    watch_on(ALLOC_LIMIT);
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let mut rng = Rng(o.seed | 1);
    let t0 = std::time::Instant::now();
    let (mut i, mut msgs, mut errs, mut worst) = (0usize, 0usize, 0usize, 0usize);
    while o.more(i, t0) {
        // the stream for this case, built here so a case index alone reproduces it
        let mut stream = Vec::new();
        let frames = 1 + rng.below(24);
        for _ in 0..frames {
            ws_frame(&mut rng, &mut stream);
        }
        if rng.below(4) == 0 {
            let cut = rng.below(stream.len() + 1);
            stream.truncate(cut);
        }
        let bad_upgrade = rng.below(50) == 0;
        i += 1;
        if i - 1 < o.start {
            continue;
        }
        eprintln!("fuzz case {}: ws ({frames} frames, {} bytes)", i - 1, stream.len());
        let srv = {
            let l = l.try_clone().map_err(|e| e.to_string())?;
            std::thread::spawn(move || {
                let Ok((mut c, _)) = l.accept() else { return };
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                    line.clear();
                }
                if bad_upgrade {
                    // an answer that never ends its headers: the client must give up at the handshake cap
                    let _ = c.write_all(b"HTTP/1.1 101 OK\r\n");
                    let _ = c.write_all(&vec![b'x'; 2 * melee_core::inlimits::WS_MAX_HANDSHAKE]);
                    return;
                }
                let _ = c.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
                let _ = c.write_all(&stream);
                let _ = c.shutdown(std::net::Shutdown::Write);
                // drain what the client writes back (pongs) until it hangs up
                let mut sink = [0u8; 4096];
                while std::io::Read::read(&mut c, &mut sink).unwrap_or(0) > 0 {}
            })
        };
        case_start(i - 1);
        peak_reset();
        match melee_net::slippi_mm::Ws::connect(&format!("ws://127.0.0.1:{port}/"), std::time::Duration::from_secs(5)) {
            Ok(mut ws) => loop {
                match ws.recv_text() {
                    Ok(_) => msgs += 1,
                    Err(_) => {
                        errs += 1;
                        break;
                    }
                }
            },
            Err(_) => errs += 1,
        }
        srv.join().map_err(|_| "server thread".to_string())?;
        worst = worst.max(watch_peak());
        case_end();
    }
    Ok(format!(
        "{i} streams from seed {:#x}: {msgs} messages, {errs} ends, {:.1} s; largest allocation while receiving {}, peak RSS {} KiB",
        o.seed,
        t0.elapsed().as_secs_f32(),
        mib(worst),
        peak_rss_kib()
    ))
}

/// `--fuzz-kind dat|json|ws` (default dat).
fn fuzz_kind(args: &[String]) -> String {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    get("--fuzz-kind").unwrap_or_else(|| "dat".into())
}
fn fuzz_one(args: &[String]) -> (&'static str, Result<String, String>) {
    match fuzz_kind(args).as_str() {
        "json" => ("json fuzz", fuzz_json(args)),
        "ws" => ("websocket fuzz", fuzz_ws(args)),
        _ => ("archive fuzz", fuzz_archives(args)),
    }
}

/// `--retail-sweep`: every archive on the disc through `archive::decode` with the caps on (none may be refused), and
/// the largest single allocation and decode seen, against the caps. Diagnostics for the caps' headroom.
fn retail_sweep(args: &[String]) -> Result<String, String> {
    let iso = crate::iso_path(args)?;
    let mut disc = melee_engine::gcm::Gcm::open(&iso).map_err(|e| format!("disc: {e}"))?;
    let mut files = Vec::new();
    for p in disc.file_paths() {
        let lp = p.to_ascii_lowercase();
        if !(lp.ends_with(".dat") || lp.ends_with(".usd")) {
            continue;
        }
        if let Ok(b) = disc.read(&p) {
            if b.len() >= 0x20 && u32::from_be_bytes(b[0..4].try_into().unwrap()) as usize == b.len() {
                files.push((p, b));
            }
        }
    }
    let cap = files.iter().map(|f| f.1.len()).max().unwrap_or(0) + 64;
    let h = melee_engine::Host::boot(disc, 256 << 20)?;
    melee_engine::install();
    melee_link::install_retail();
    let buf = host_buffer(cap, h)?;
    watch_on(ALLOC_LIMIT);
    let (mut refused, mut worst, mut ratio) = (Vec::new(), (0usize, String::new()), (0f64, String::new()));
    for (p, b) in &files {
        crate::ALLOC_PEAK.store(0, std::sync::atomic::Ordering::Relaxed);
        let (got, why) = unsafe { melee_engine::dat_regress::run(buf, b) };
        let peak = watch_peak();
        let data = b.len().saturating_sub(0x20);
        let r = peak as f64 / (melee_core::gcdecode::ARRAY_CAP_MIN + data * melee_core::gcdecode::CAP_PER_DATA_BYTE) as f64;
        if peak > worst.0 {
            worst = (peak, p.clone());
        }
        if r > ratio.0 {
            ratio = (r, p.clone());
        }
        if got == melee_engine::dat_regress::Want::Refused {
            refused.push(format!("{p}: {why}"));
        }
    }
    for r in &refused {
        println!("     refused: {r}");
    }
    ensure(refused.is_empty(), &format!("{} retail archive(s) refused", refused.len()))?;
    Ok(format!(
        "{} archives decode; largest single allocation {} ({}), at most {:.1}% of a file's per-array cap ({})",
        files.len(),
        mib(worst.0),
        worst.1,
        ratio.0 * 100.0,
        ratio.1
    ))
}

/// `--fuzz-supervise`: run the fuzz pass in child processes, and when one stops, note its case and the reason and go on
/// from the next case (a shipped build stops at the first panic). Exploration only; the gate runs the plain pass.
/// With `--fuzz-secs S` the whole run (all children) ends after S seconds. A child's stderr is read as it comes (only
/// the last lines are kept), so a long pass that names every case stays small.
fn fuzz_supervised(args: &[String]) -> ExitCode {
    use std::io::BufRead;
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let secs: Option<f64> = get("--fuzz-secs").and_then(|v| v.parse().ok());
    let iters: usize = get("--fuzz-iters").and_then(|v| v.parse().ok()).unwrap_or(if secs.is_some() { usize::MAX } else { 400 });
    let mut start: usize = get("--fuzz-start").and_then(|v| v.parse().ok()).unwrap_or(0);
    let exe = std::env::current_exe().expect("exe");
    let t0 = std::time::Instant::now();
    let mut findings: Vec<(usize, String)> = Vec::new();
    let mut summaries: Vec<String> = Vec::new();
    while start < iters && findings.len() < 200 {
        let left = secs.map(|s| s - t0.elapsed().as_secs_f64());
        if left.is_some_and(|l| l <= 1.0) {
            break;
        }
        let mut a: Vec<String> = args.iter().filter(|x| *x != "--fuzz-supervise").cloned().collect();
        for k in ["--fuzz-start", "--fuzz-secs"] {
            if let Some(i) = a.iter().position(|x| x == k) {
                a.drain(i..i + 2);
            }
        }
        a.extend(["--fuzz-only".into(), "--fuzz-start".into(), start.to_string()]);
        if let Some(l) = left {
            a.extend(["--fuzz-secs".into(), format!("{l:.1}")]);
        }
        let mut child = match std::process::Command::new(&exe).args(&a).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => {
                println!("FAIL fuzz: spawn: {e}");
                return ExitCode::FAILURE;
            }
        };
        let stdout = child.stdout.take().unwrap();
        let out_t = std::thread::spawn(move || std::io::BufReader::new(stdout).lines().map_while(Result::ok).collect::<Vec<_>>());
        let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
        let mut last_case: Option<(usize, String)> = None;
        for l in std::io::BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok) {
            if let Some(rest) = l.strip_prefix("fuzz case ") {
                if let Some(n) = rest.split(':').next().and_then(|n| n.parse::<usize>().ok()) {
                    last_case = Some((n, l.clone()));
                }
                continue;
            }
            tail.push_back(l);
            if tail.len() > 40 {
                tail.pop_front();
            }
        }
        let status = child.wait().expect("wait");
        let outl = out_t.join().unwrap_or_default();
        if status.success() {
            summaries.extend(outl);
            break;
        }
        let err: Vec<&String> = tail.iter().collect();
        let why = err.iter().skip_while(|l| !l.contains("panicked at")).take(2).map(|s| s.as_str()).collect::<Vec<_>>().join(" | ");
        let why = if why.is_empty() { format!("exit {:?}: {}", status.code(), err.iter().rev().take(6).map(|s| s.as_str()).collect::<Vec<_>>().join(" | ")) } else { why };
        let Some((c, line)) = last_case else {
            println!("FAIL fuzz: child stopped before a case: {why} | {}", outl.join(" | "));
            return ExitCode::FAILURE;
        };
        println!("finding: case {c}: {line} | {why}");
        findings.push((c, why));
        start = c + 1;
    }
    for l in &summaries {
        println!("{l}");
    }
    println!("fuzz supervise: {} findings in {:.0} s", findings.len(), t0.elapsed().as_secs_f64());
    ExitCode::SUCCESS
}

pub fn run(args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "--fuzz-supervise") {
        return fuzz_supervised(args);
    }
    if args.iter().any(|a| a == "--fuzz-only") {
        let (name, r) = fuzz_one(args);
        return if check(name, r) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    if args.iter().any(|a| a == "--retail-sweep") {
        return if check("retail sweep", retail_sweep(args)) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let mut ok = true;
    ok &= check("validate", melee_net::validate::self_check().map(|n| format!("{n} selection / rules / replay-option / clamp cases")));
    ok &= check("scenario", scenario_cases());
    ok &= check("slippi", slippi_cases());
    ok &= check("netplay", netplay_cases());
    ok &= check("replay", replay_cases());
    ok &= check("jpeg", jpeg_cases());
    ok &= check("archive fuzz", fuzz_archives(args));
    ok &= check("dat regressions", dat_regressions());
    // fixed counts for the short passes (the gate's --fuzz-iters is the archive pass's)
    let with_iters = |n: &str| {
        let mut a: Vec<String> = args.to_vec();
        if let Some(i) = a.iter().position(|x| x == "--fuzz-iters") {
            a.drain(i..(i + 2).min(a.len()));
        }
        a.extend(["--fuzz-iters".to_string(), n.to_string()]);
        a
    };
    ok &= check("json fuzz", fuzz_json(&with_iters("3000")));
    ok &= check("websocket fuzz", fuzz_ws(&with_iters("200")));
    println!("{}", if ok { "HARDENING OK" } else { "HARDENING FAILED" });
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
