//! `melee play --replay FILE.slp`: a Slippi replay played in the normal game window (docs/rust-port/notes/spectate-replay.md).
//!
//! The match is the one `melee golden --slp` simulates, set up by the same code: `slp_open` (the Game Start block
//! converted by `slpcheck::convert`, the seed, the replay's Gecko-derived codes: widescreen, UCF, Pokemon Stadium,
//! DbLevel, Neutral Spawn), `replay_modes_active`, `Engine::boot_vs` and `install_replay`; every frame runs
//! [`replay_frame`] (the player's `Replay_Tick` and the recorded seed) and then `Engine::tick`, as golden's loop does.
//! The only additions are presentation: the GX frames go to a `Presenter` in a `run_windowed` window, the sound plays,
//! and the replay controls (replay_ctl.rs: pause, step, speed, camera) pace the ticks.
//!
//! `--hash-out FILE` writes golden's CSV (`frame,hash,seed,...`, one row per engine tick, [`csv_row`]) so a windowed
//! playback can be compared with `melee golden --slp FILE --out GOLDEN.csv --frames N` row for row.
//!
//! The sim view: a console replay names none, and golden then runs the C recordings' fixed 16:9 camera scale (engine.rs
//! `boot_host`). A rendered run takes the view hooks instead, so the playback sets the session's sim view to that same
//! 16:9 (the projection scale the VS scene answers is then bit-identical) and the presenter draws 16:9 content.
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use melee_platform::gfx::Presenter;
use melee_platform::pad::*;
use melee_platform::{run_windowed, Game, PadSystem};
use winit::window::Window;

fn log(m: &str) {
    eprintln!("slpplay: {m}");
}

/// A Slippi replay: the `.slp` / `.slpz` extension, else the file's UBJSON start (`{U\x03raw[$U#l`) or an `.slpz` header.
pub fn is_slp(path: &str) -> bool {
    if std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("slp") || e.eq_ignore_ascii_case("slpz")) {
        return true;
    }
    use std::io::Read;
    let mut head = [0u8; 24];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head[..n].starts_with(b"{U\x03raw")
        || (n == 24 && {
            let w = |i: usize| u32::from_be_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
            // the slpz header (melee_data::slp::is_slpz) without the file length: version 0, ascending offsets
            w(0) == 0 && 24 <= w(4) && w(4) <= w(8) && w(8) <= w(12) && w(12) <= w(16)
        })
}

/// golden's CSV header (main.rs `golden_engine`).
pub(crate) const CSV_HEADER: &str = "frame,hash,seed,items,itemsum,s0,s1,s2,s3,s4,s5,s6,s7,s8,s9,s10,s11\n";

/// One golden CSV row: engine tick `f` and its `Engine::neutral_row`.
pub(crate) fn csv_row(f: usize, r: &[u32; 16]) -> String {
    let mut s = format!("{f},{:08X},{:08X},{},{:08X}", r[0], r[1], r[2], r[3]);
    for w in &r[4..16] {
        s.push_str(&format!(",{w:08X}"));
    }
    s.push('\n');
    s
}

/// Before each engine tick of a replay (gmscene.c: `Replay_Tick`, then the forced seed): the fighters read the
/// recorded inputs through the `Replay_*` platform hooks `install_replay` set.
pub(crate) fn replay_frame() {
    let pl = unsafe { crate::r_in() };
    pl.tick();
    let sd = pl.playback_seed();
    if sd != 0 {
        melee_runtime::tu::random::global::state().set_logic_seed(sd);
    }
}

struct SlpPlay {
    e: melee_engine::Engine,
    presenter: Option<Presenter>,
    /// The game frame `MELEE_FRAME_DUMP` last wrote.
    last_dump_frame: Option<u32>,
    frame: Option<Vec<melee_gx::draw::DrawCmd>>,
    packed: Option<melee_gx::render::Packed>,
    audio: Option<crate::audio::Audio>,
    ctl: crate::replay_ctl::Ctl,
    tick_no: u64,
    /// render ticks since the match scene ended (the window closes after a moment unless `--replay-stay`)
    end_age: Option<u32>,
    stay: bool,
    /// the player's last recorded frame: a replay whose scene never ends stops this long after it
    last_frame: i32,
    hash_out: Option<std::io::BufWriter<std::fs::File>>,
    /// `--checksum-out FILE` (test only: compiled out of real-net builds): per engine tick, the rollback session's checksum (`RbSession::checksum`: the NHV1 word
    /// with the sim mods' word, `| 1`) and Slippi online's desync checksum, beside `--hash-out` (the presentation-only
    /// proof compares both with and without a skin override).
    checksum_out: Option<std::io::BufWriter<std::fs::File>>,
    interp: bool,
    quit: bool,
    failed: Option<String>,
    /// A file still being written (raw length 0: a live spectator's, Hero's "Watch live"): read again as it grows.
    live: Option<Live>,
    /// Started from the menus: this process's environment as it was, for the game that goes back there.
    back: Option<Vec<(std::ffi::OsString, std::ffi::OsString)>>,
    /// `--max-frames N`: stop after N engine ticks (benchmarks; the window closes at once).
    max_frames: Option<u64>,
    /// `--replay-end F` (a melee:// link's `end=`): pause once at match frame F (engine tick F + 124)
    end_pause: Option<u64>,
    /// The present check (as retail_flow's PresentCheck, logged at exit): presents with a new frame, presents that
    /// showed the previous one again, (unused), new frames under 40 draws. Ticks never shown = ticks - fresh frames.
    pcheck: [u64; 4],
}

struct Live {
    path: String,
    len: usize,
    changed: Instant,
    checked: Instant,
}

/// A live file that has not grown for this long is taken as finished (the feed or the writer went away).
const LIVE_IDLE: Duration = Duration::from_secs(15);

/// Whether a `.slp`'s raw element is still open (declared length 0, as Slippi Dolphin writes a game in progress).
pub fn in_progress(data: &[u8]) -> bool {
    let key = b"raw[$U#l";
    data.windows(key.len()).position(|w| w == key).is_some_and(|i| data.get(i + 8..i + 12) == Some(&[0, 0, 0, 0][..]))
}

impl SlpPlay {
    /// Live: the next frame is not in the file yet. Read it again (at most every 50 ms); true while it should wait.
    fn live_wait(&mut self) -> bool {
        let Some(l) = self.live.as_mut() else { return false };
        let pl = unsafe { crate::r_in() };
        if pl.frame < pl.r.last {
            return false;
        }
        if l.checked.elapsed() < Duration::from_millis(50) {
            return true;
        }
        l.checked = Instant::now();
        let data = melee_data::slp::read_replay(&l.path).unwrap_or_default();
        if data.len() != l.len {
            l.len = data.len();
            l.changed = Instant::now();
            let done = !in_progress(&data);
            if pl.reload_slp(&data) {
                self.last_frame = pl.r.last;
            }
            if done {
                log(&format!("live: the game's file is complete ({} frames)", pl.r.last + 124));
                self.live = None;
                return false;
            }
        } else if l.changed.elapsed() > LIVE_IDLE {
            log("live: the file stopped growing; playing to its end");
            self.live = None;
            return false;
        }
        pl.frame >= pl.r.last
    }

    /// One engine tick of the replay (golden's loop body: replay frame, tick, the hash row).
    fn step(&mut self) -> bool {
        if self.live_wait() {
            return false;
        }
        let f = self.e.frames;
        replay_frame();
        let alive = self.e.tick();
        // a replay is one fight scene: tell the host so, as retail_flow does at each scene change (the arena's
        // pre-fault window drops to its fight size, the asset worker and recheap hold still); host state only.
        // Repeats are one atomic swap.
        melee_engine::asset::scene_prefetch(if alive { melee_types::GS_VS as i32 } else { -1 });
        crate::clip::cam_log(unsafe { crate::r_in() }.frame); // MELEE_CAM_LOG (the clip's view check)
        if let Some(fr) = melee_engine::gxbridge::take_frame() {
            self.frame = Some(fr);
            self.packed = melee_engine::gxbridge::shim().gx.packed.take();
        }
        // golden's loop: the tick on which the scene ends writes no row
        if let (true, Some(w)) = (alive, self.hash_out.as_mut()) {
            use std::io::Write;
            let _ = w.write_all(csv_row(f as usize, &self.e.neutral_row()).as_bytes());
        }
        if let (true, Some(w)) = (alive, self.checksum_out.as_mut()) {
            use std::io::Write;
            // play_net's ModesGame::game_hash, the value RbSession stores for checksum(frame)
            let rb = melee_modhost::session_hash(self.e.neutral_row()[0]) | 1;
            let _ = writeln!(w, "{f},{rb:08X},{:08X}", melee_fighter::slippi_online::checksum());
        }
        let past_end = unsafe { crate::r_in() }.frame > self.last_frame + 600;
        if !alive || past_end {
            log(&format!("the replay ended at engine tick {} (replay frame {}){}", self.e.frames, unsafe { crate::r_in() }.frame, if past_end { ": past its last frame" } else { "" }));
            if let Some(w) = self.hash_out.as_mut() {
                use std::io::Write;
                let _ = w.flush();
            }
            if let Some(w) = self.checksum_out.as_mut() {
                use std::io::Write;
                let _ = w.flush();
            }
            self.end_age = Some(0);
            return false;
        }
        true
    }
}

impl SlpPlay {
    fn tick_inner(&mut self, pads: &mut PadSystem) {
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        pads.read(&mut st); // the replay's own inputs drive the match; the pads are read to keep the queue drained, and for Start
        if self.end_age.is_some_and(|t| t >= 119) || st.iter().any(|p| p.err == 0 && p.button & PAD_BUTTON_START != 0) {
            if let Some(env) = self.back.take() {
                self.quit = true;
                to_the_menus(env);
            }
        }
        crate::hang::beat();
        self.tick_no += 1;
        // the window's keys always go to the replay controls (no UI here holds them)
        match pads.ui_keys.as_mut() {
            Some(q) => {
                let keys = std::mem::take(q);
                self.ctl.keys(&keys);
            }
            None => pads.ui_keys = Some(Vec::with_capacity(64)),
        }
        self.ctl.on_tick(self.tick_no);
        if let Some(t) = self.end_age.as_mut() {
            *t += 1;
            if *t >= 120 && !self.stay {
                self.quit = true;
            }
        } else {
            if let Some(s) = self.ctl.seek.take() {
                use crate::replay_ctl::Seek;
                // forward only: a .slp playback keeps no snapshots; the skipped ticks run unpaced (and are hashed)
                let now = self.e.frames as usize;
                let target = match s {
                    Seek::Tick(t) => Some(t),
                    Seek::MatchFrame(m) => Some(m as usize + 124),
                    Seek::Rel(d) if d > 0 => Some(now + d as usize),
                    _ => None,
                };
                match target.filter(|&t| t > now) {
                    Some(t) => {
                        log(&format!("seek forward to engine tick {t}"));
                        while (self.e.frames as usize) < t && self.step() {}
                    }
                    None => log("seek back: a Slippi replay plays forward only"),
                }
            }
            self.ctl.apply_camera();
            for _ in 0..self.ctl.steps() {
                if !self.step() {
                    break;
                }
                if self.end_pause.is_some_and(|n| self.e.frames as u64 >= n) {
                    log(&format!("--replay-end: paused at engine tick {}", self.e.frames));
                    self.end_pause = None;
                    self.ctl.paused = true;
                    break;
                }
                if self.max_frames.is_some_and(|n| self.e.frames as u64 >= n) {
                    log(&format!("max frames reached at engine tick {}", self.e.frames));
                    if let Some(w) = self.hash_out.as_mut() {
                        use std::io::Write;
                        let _ = w.flush();
                    }
                    if let Some(w) = self.checksum_out.as_mut() {
                        use std::io::Write;
                        let _ = w.flush();
                    }
                    self.quit = true;
                    break;
                }
            }
        }
        if let Some(a) = self.audio.as_mut() {
            a.tick();
        }
    }
}

/// A new game, which starts in the menus.
fn to_the_menus(env: Vec<(std::ffi::OsString, std::ffi::OsString)>) {
    use crate::retail_flow::browser::{plain_args, REPLAY_BACK};
    if std::env::var("MELEE_BROWSER_DRY_RUN").is_ok_and(|v| v == "1") {
        return log("relaunch (dry run) for the main menu");
    }
    let start = |exe| std::process::Command::new(exe).args(plain_args()).env_clear().envs(env).env("MELEE_BOOT_MENU", "1").env_remove(REPLAY_BACK).spawn();
    match std::env::current_exe().and_then(start) {
        Ok(_) => log("back to the main menu"),
        Err(e) => log(&format!("the main menu could not start: {e}")),
    }
}

impl Drop for SlpPlay {
    fn drop(&mut self) {
        let c = self.pcheck;
        let ticks = self.e.frames as u64;
        log(&format!(
            "present check: {ticks} engine ticks, {} fresh frames, {} repeat presents, {} ticks never shown, {} BLACK frames",
            c[0],
            c[1],
            ticks.saturating_sub(c[0]),
            c[3]
        ));
    }
}

impl Game for SlpPlay {
    fn tick(&mut self, pads: &mut PadSystem) {
        self.tick_inner(pads);
        // MELEE_FRAME_DUMP: every frame in flight is read back and written before the run ends
        if self.quit {
            if let Err(e) = crate::frame_dump::finish(self.presenter.as_ref()) {
                eprintln!("play: frame dump: FAILED: {e}");
                self.failed = Some(format!("frame dump: {e}"));
            }
        }
    }


    fn set_interp(&mut self, on: bool) -> bool {
        // through apply_chunk too: the replay decodes on its thread without trim (16 KB mid-frame chunks), the
        // combination whose FIFO decode lost its place with pose capture; whole-frame jobs while it is on (rv46)
        self.interp = crate::play_net::apply_interp(on, "replay");
        self.interp
    }

    fn present(&mut self, window: &Arc<Window>, alpha: f64) {
        if self.presenter.is_none() {
            match Presenter::new(window.clone()) {
                Ok(mut p) => {
                    melee_engine::gxbridge::shim().gx.set_pipe_factory(p.renderer.pipe_factory());
                    p.offthread_drop = Some(|q| !melee_engine::arena::contains(q));
                    self.presenter = Some(p)
                }
                Err(e) => {
                    self.failed = Some(e);
                    self.quit = true;
                    return;
                }
            }
        }
        let frame = self.frame.take();
        match frame.as_ref() {
            Some(f) => {
                self.pcheck[0] += 1;
                if f.len() < 40 {
                    self.pcheck[3] += 1;
                }
            }
            None if self.end_age.is_none() && self.tick_no > 1 => self.pcheck[1] += 1,
            None => {}
        }
        let packed = self.packed.take();
        let p = self.presenter.as_mut().unwrap();
        p.set_true_widescreen(melee_engine::view::renderer_widen());
        p.set_content_aspect(melee_engine::view::aspect());
        let pose = if frame.is_some() { melee_engine::gxbridge::shim().gx.pose.take() } else { None };
        p.set_match_scene(true);
        let fresh = frame.is_some();
        p.present_posed(&melee_engine::gxbridge::shim().gx.state, frame, pose, packed, self.interp.then_some(alpha));
        // MELEE_FRAME_DUMP (retail_flow::frame_dump_present): the replay's frames by game frame, once each
        if fresh {
            let f = melee_modes::tu_ext::gm_GetFrameCount();
            crate::retail_flow::frame_dump_present(p, f, &mut self.last_dump_frame);
            // MELEE_FRAME_DUMP_RANGE: nothing more to write once past its last frame
            if crate::retail_flow::frame_dump().is_some() && crate::retail_flow::frame_dump_range().is_some_and(|(_, b)| f > b) && !self.quit {
                eprintln!("play: frame dump: past MELEE_FRAME_DUMP_RANGE (frame {f}), ending the replay");
                self.quit = true;
            }
        }
        if let Err(e) = crate::frame_dump::pump(p) {
            self.failed = Some(format!("frame dump: {e}"));
            self.quit = true;
        }
        if let Some(e) = p.renderer.gpu_fault() {
            self.failed = Some(format!("GPU error, stopping: {e}"));
            self.quit = true;
        }
    }

    fn resized(&mut self, w: u32, h: u32) {
        melee_engine::view::set_window(w, h);
        if let Some(p) = self.presenter.as_mut() {
            p.resize(w, h);
        }
    }

    fn should_quit(&self) -> bool {
        self.quit
    }

    fn display_stats(&mut self) -> Option<(u64, u64, f64)> {
        self.presenter.as_ref().and_then(|p| p.frame_stats())
    }

    fn set_hud(&mut self, lines: Option<Vec<melee_platform::overlay::Line>>) {
        if let Some(p) = self.presenter.as_mut() {
            // --hide-hud: no performance HUD either (a clean picture)
            p.hud = lines.filter(|_| !melee_engine::present_mask::hud());
        }
    }
}

/// `melee play --replay FILE.slp [--hash-out CSV] [--max-frames N] [--replay-stay] [--replay-paused | --replay-speed X | --replay-ctl ..]
/// [--no-audio] [--hide-names] [--hide-hud] [window options]`.
pub fn play(args: &[String], path: &str) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let has = |k: &str| args.iter().any(|a| a == k);
    let back = std::env::var_os(crate::retail_flow::browser::REPLAY_BACK).map(|_| std::env::vars_os().collect());
    match crate::display::setup(args) {
        Ok(d) => crate::profile::start(&d, args),
        Err(e) => {
            eprintln!("play: {e}");
            return ExitCode::from(2);
        }
    }
    let Ok(iso) = crate::iso_path(args) else {
        eprintln!("play: --replay {path}: no disc image (--iso or GW_ISO_VANILLA)");
        return ExitCode::from(2);
    };
    crate::crash::note_disc(&iso);
    // golden's setup, in golden's order: the mods, the sound, the replay (codes, seed, scene), the boot, the player
    // `--skins MAP.json` (alias `--skin-map`, skin_map.rs): the render map's skins, then the per-port override;
    // without one, the replay's own metadata `skins` key (plan Task 7: installed or cached skins only, never fetched)
    // no mods folder set: one made for this run (removed when the replay ends)
    let (args_m, _skin_tmp) = crate::skin_map::ensure_mods_dir(args);
    let args = &args_m[..];
    let margs = match crate::skin_map::apply_args_or_metadata(args, path, true, true) {
        None => args.to_vec(),
        Some(Ok(ids)) => crate::skin_map::with_enabled(args, &ids),
        Some(Err(e)) => {
            eprintln!("play: --skins: {e}");
            return ExitCode::from(2);
        }
    };
    if let Err(er) = crate::set_engine_mods(&margs) {
        eprintln!("play: mods: {er}");
        return ExitCode::FAILURE;
    }
    let audio = if !has("--no-audio") && crate::cfg::flag("audio", true) {
        match crate::audio::Audio::boot(&iso, false) {
            Ok(a) => {
                crate::engine_audio::attach(false);
                // the stage BGM pick below makes the RNG draw that golden's pre-draw stands for (golden --audio)
                // SAFETY: single-threaded start-up, before the engine reads it.
                unsafe { std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "0") };
                Some(a)
            }
            Err(e) => {
                log(&format!("audio off: {e}"));
                None
            }
        }
    } else {
        None
    };
    let (pl, scn, seed) = match crate::slp_open(path, None) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("play: --replay: {e}");
            return ExitCode::from(2);
        }
    };
    let last_frame = pl.r.last;
    let live = melee_data::slp::read_replay(path).ok().filter(|d| in_progress(d)).map(|d| {
        log("live: the file is still being written; it plays as it grows (Watch live)");
        Live { path: path.to_string(), len: d.len(), changed: Instant::now(), checked: Instant::now() }
    });
    // the director camera (director.rs; --camera auto | --camera-script FILE): presentation only
    if get("--camera").is_some() || get("--camera-script").is_some() {
        let file = melee_data::slp::read_replay(path).map_err(|e| e.to_string()).and_then(|d| melee_data::slp::parse(&d, true));
        match file.and_then(|f| crate::director::from_args(args, &f, "replay")) {
            Ok(_) => {}
            Err(e) => {
                eprintln!("play: {e}");
                return ExitCode::from(2);
            }
        }
    }
    // SAFETY: single-threaded start-up, before the engine reads them.
    unsafe {
        std::env::set_var("MELEE_TEST_SEED", seed.to_string());
        if std::env::var_os("MELEE_ENGINE_PRE_DRAWS").is_none() {
            std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "1");
        }
        melee_engine::engine::RENDER = true;
    }
    if melee_engine::view::sim_view().is_none() {
        // golden's fixed camera scale for a replay without a sim view (see the module doc)
        melee_engine::view::set_sim_view((1920.0f32 / 1080.0f32).to_bits());
    }
    crate::replay_modes_active(pl.slippi_version());
    // --hide-names / --hide-hud (hide.rs): presentation only
    crate::hide::apply(args, "replay");
    let booted = crate::engine_disc(&iso).and_then(|disc| melee_engine::Engine::boot_vs(disc, 64 << 20, PadSystem::headless(), scn));
    crate::install_replay(pl);
    let e = match booted {
        Ok(e) => e,
        Err(er) => {
            eprintln!("play: --replay {path}: {er}");
            return ExitCode::FAILURE;
        }
    };
    if audio.is_some() {
        crate::engine_audio::start_stage_bgm();
    }
    // GX decode on its own thread, as the retail flow does outside rollback (retail_flow.rs `boot`): a .slp playback
    // keeps no snapshots, so this is the offline path. Without it the FIFO decode, draw building and packing ran inside
    // every tick (Hero's replay bench read them as tick time). MELEE_GX_SYNC=1 keeps decoding in the tick.
    if std::env::var_os("MELEE_GX_SYNC").is_none() {
        melee_engine::gxbridge::enable_async();
        // one presented frame per tick: take the previous tick's frame, waiting for it if the decode thread is behind
        // (a one-tick display delay, never a dropped frame)
        melee_engine::gxbridge::shim().max_in_flight = Some(1);
        log("GX decode on its thread (one frame in flight)");
    }
    let hash_out = match get("--hash-out") {
        Some(p) => match std::fs::File::create(&p) {
            Ok(f) => {
                let mut w = std::io::BufWriter::new(f);
                use std::io::Write;
                let _ = w.write_all(CSV_HEADER.as_bytes());
                Some(w)
            }
            Err(er) => {
                eprintln!("play: --hash-out {p}: {er}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    // test-only (the presentation-only proof): compiled out of real-net builds, as MELEE_SKIN_OVERRIDE_TEST is
    #[cfg(not(feature = "real-net"))]
    let checksum_out = {
        match get("--checksum-out") {
            Some(p) => match std::fs::File::create(&p) {
                Ok(f) => {
                    let mut w = std::io::BufWriter::new(f);
                    use std::io::Write;
                    let _ = w.write_all(b"frame,rollback,slippi\n");
                    Some(w)
                }
                Err(er) => {
                    eprintln!("play: --checksum-out {p}: {er}");
                    return ExitCode::from(2);
                }
            },
            None => None,
        }
    };
    #[cfg(feature = "real-net")]
    let checksum_out: Option<std::io::BufWriter<std::fs::File>> = None;
    let ctl = crate::replay_ctl::Ctl::from_args(args).unwrap_or_else(crate::replay_ctl::Ctl::new);
    log(&format!("{} frames, controls: {}", last_frame + 124, ctl.state()));
    let game = SlpPlay {
        e,
        presenter: None,
        last_dump_frame: None,
        frame: None,
        packed: None,
        audio,
        ctl,
        tick_no: 0,
        end_age: None,
        stay: has("--replay-stay"),
        last_frame,
        hash_out,
        checksum_out,
        interp: false,
        quit: false,
        failed: None,
        live,
        back,
        max_frames: get("--max-frames").and_then(|v| v.parse().ok()),
        end_pause: get("--replay-end").and_then(|v| v.parse::<u64>().ok()).map(|f| f + 124),
        pcheck: [0; 4],
    };
    let title = std::env::var("MELEE_WINDOW_TITLE").unwrap_or_else(|_| format!("{} replay", crate::play::window_title(None)));
    let scripted = std::env::var_os("MELEE_PAD_SCRIPT").is_some_and(|v| !v.is_empty());
    let cfg = crate::display::current().window_config(title, !scripted);
    let mut pads = PadSystem::interactive();
    if scripted {
        pads.set_ignore_adapter(true);
        pads.gamepads = melee_platform::pad_read::GamepadSource::Fixed(Default::default());
    }
    match run_windowed(game, pads, cfg) {
        Ok((ticks, _)) => {
            log(&format!("closed after {ticks} ticks"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("play: event loop: {e}");
            ExitCode::FAILURE
        }
    }
}
