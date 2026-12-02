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

/// Extract per-port Slippi connect codes (`metadata.players.<0..3>.names.code`) from `.slp` UBJSON bytes.
/// Takeover's own-port match: per port, the metadata connect code plus the Game Start's connect code and display
/// name (Shift-JIS, fullwidth in Slippi's files), decoded to text; `takeover::norm_code` compares them.
fn takeover_codes(raw: &[u8]) -> [Vec<String>; 4] {
    let md = extract_slp_connect_codes(raw);
    let mut out: [Vec<String>; 4] = Default::default();
    for p in 0..4 {
        out[p].extend(md[p].clone());
    }
    let key = b"raw[$U#l";
    let Some(i) = raw.windows(key.len()).position(|w| w == key) else { return out };
    let r = i + 12;
    if raw.get(r) != Some(&0x35) {
        return out;
    }
    let n = raw[r + 1] as usize;
    let mut gs_len = None;
    let mut k = r + 2;
    while k + 2 < r + 1 + n && k + 2 < raw.len() {
        if raw[k] == 0x36 {
            gs_len = Some(u16::from_be_bytes([raw[k + 1], raw[k + 2]]) as usize);
        }
        k += 3;
    }
    let g = r + 1 + n;
    let (Some(len), Some(&0x36)) = (gs_len, raw.get(g)) else { return out };
    let Some(gs) = raw.get(g..g + 1 + len) else { return out };
    for p in 0..4 {
        for (off, w) in [(0x221 + 10 * p, 10), (0x1A5 + 31 * p, 31)] {
            if let Some(b) = gs.get(off..off + w) {
                let s = sjis_text(b);
                if !s.trim().is_empty() && !out[p].contains(&s) {
                    out[p].push(s);
                }
            }
        }
    }
    out
}

/// The Shift-JIS subset Slippi writes in codes and names: ASCII, fullwidth digits/letters, '#' and the ideographic space.
fn sjis_text(b: &[u8]) -> String {
    let mut s = String::new();
    let mut i = 0;
    while i < b.len() && b[i] != 0 {
        let c = b[i];
        if c < 0x80 {
            s.push(c as char);
            i += 1;
            continue;
        }
        let d = b.get(i + 1).copied().unwrap_or(0);
        let ch = match (c, d) {
            (0x82, 0x4F..=0x58) => (b'0' + d - 0x4F) as char,
            (0x82, 0x60..=0x79) => (b'A' + d - 0x60) as char,
            (0x82, 0x81..=0x9A) => (b'a' + d - 0x81) as char,
            (0x81, 0x94) => '#',
            (0x81, 0x40) => ' ',
            _ => '?',
        };
        s.push(ch);
        i += 2;
    }
    s
}

/// The sync check's recording (takeover playback): the post-frame states, when the file parses.
fn sync_check(path: &str) -> Option<SyncCheck> {
    let data = melee_data::slp::read_replay(path).ok()?;
    let file = melee_data::slp::parse(&data, true).ok()?;
    let ports: Vec<usize> = (0..4).filter(|&p| file.post.iter().any(|q| q.port as usize == p && !q.follower)).collect();
    let posts = (0..4).map(|p| if ports.contains(&p) { file.post_by_port(p) } else { Vec::new() }).collect();
    crate::slpcheck::install_capture(file.version[0] < 3);
    Some(SyncCheck { posts, first: file.first_frame, ports, bad: None })
}

pub(crate) fn extract_slp_connect_codes(raw: &[u8]) -> [Option<String>; 4] {
    let mut out: [Option<String>; 4] = [None, None, None, None];
    let md_key = b"U\x08metadata";
    let Some(md_pos) = raw.windows(md_key.len()).rposition(|w| w == md_key) else {
        return out;
    };
    let md = &raw[md_pos..];
    let pl_key = b"U\x07players{";
    let Some(pl_pos) = md.windows(pl_key.len()).position(|w| w == pl_key) else {
        return out;
    };
    let pl_slice = &md[pl_pos + pl_key.len()..];
    let code_key = b"U\x04codeSU";
    // Find each `"U\x01<port>{"` entry in `players{...}` and extract `U\x04codeSU<len><bytes>` within it.
    let mut port_starts: Vec<(usize, usize)> = Vec::new();
    for p in 0..4u8 {
        let pat = [b'U', 1, b'0' + p, b'{'];
        if let Some(pos) = pl_slice.windows(pat.len()).position(|w| w == pat) {
            port_starts.push((pos, p as usize));
        }
    }
    port_starts.sort_unstable();
    for idx in 0..port_starts.len() {
        let (start, port) = port_starts[idx];
        let end = port_starts.get(idx + 1).map(|&(p, _)| p).unwrap_or(pl_slice.len());
        let seg = &pl_slice[start..end];
        if let Some(ck) = seg.windows(code_key.len()).position(|w| w == code_key) {
            let len_idx = ck + code_key.len();
            if let Some(&len) = seg.get(len_idx) {
                let s0 = len_idx + 1;
                let s1 = s0 + len as usize;
                if let Some(bytes) = seg.get(s0..s1) {
                    let s = String::from_utf8_lossy(bytes).trim().to_string();
                    if !s.is_empty() {
                        out[port] = Some(s);
                    }
                }
            }
        }
    }
    out
}

/// Before each engine tick of a replay (gmscene.c: `Replay_Tick`, then the forced seed): the fighters read the
/// recorded inputs through the `Replay_*` platform hooks `install_replay` set.
pub(crate) fn replay_frame() {
    let pl = unsafe { crate::r_in() };
    pl.tick();
    let sd = pl.resync_seed();
    if sd != 0 {
        melee_runtime::tu::random::global::state().set_logic_seed(sd);
    }
}

struct SlpPlay {
    e: melee_engine::Engine,
    presenter: Option<Presenter>,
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
    interp: bool,
    quit: bool,
    failed: Option<String>,
    /// A file still being written (raw length 0: a live spectator's, Hero's "Watch live"): read again as it grows.
    live: Option<Live>,
    /// `--max-frames N`: stop after N engine ticks (benchmarks; the window closes at once).
    max_frames: Option<u64>,
    /// The present check (as retail_flow's PresentCheck, logged at exit): presents with a new frame, presents that
    /// showed the previous one again, (unused), new frames under 40 draws. Ticks never shown = ticks - fresh frames.
    pcheck: [u64; 4],
    /// Experimental live win-probability eval bar (off by default, render-only).
    evalbar: crate::evalbar::EvalBar,
    /// Optional one-shot screenshot (`MELEE_EVALBAR_SHOT=[TICK,]PATH`) capturing the composed window with the bar.
    evalbar_shot: Option<(u64, String)>,
    /// Optional one-shot screenshot (`MELEE_RESULTS_MOMENTS_SHOT=PATH`) at replay end.
    results_shot: Option<String>,
    /// Multi-shot list (`MELEE_THREATZONES_SHOTS="TICK=PATH,..."`), sorted ascending by engine tick.
    threat_shots: std::collections::VecDeque<(u64, String)>,
    threat_shots_exit: bool,
    lookahead_ports: (u8, u8),
    /// the owner's pad this tick (takeover: what drives his port in your control)
    own_pad: melee_types::PADStatus,
    /// "Take over from here" (takeover.rs): Some once on and the match's two ports are known.
    to: Option<crate::takeover::Takeover>,
    /// set while the feature is on and `to` is not built yet: (args, the replay's connect codes)
    to_pending: Option<(Vec<String>, [Vec<String>; 4])>,
    /// takeover playback's sync check: the recorded post-frame states per port, and the first frame that differed
    sync: Option<SyncCheck>,
}

struct SyncCheck {
    posts: Vec<Vec<Option<melee_data::slp::Post>>>,
    first: i32,
    ports: Vec<usize>,
    bad: Option<i32>,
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
        let control = self.to.as_ref().is_some_and(|t| t.control);
        if control && self.to.as_ref().is_some_and(|t| t.over) {
            return false;
        }
        replay_frame();
        if let (true, Some(t)) = (control, self.to.as_mut()) {
            t.pre_tick(&mut self.e, self.own_pad);
        }
        let checking = !control && self.sync.as_ref().is_some_and(|c| c.bad.is_none());
        if checking {
            crate::slpcheck::cap_clear();
        }
        let alive = self.e.tick();
        if checking && alive {
            self.check_sync();
        }
        if control {
            if let Some(fr) = melee_engine::gxbridge::take_frame() {
                self.frame = Some(fr);
                self.packed = melee_engine::gxbridge::shim().gx.packed.take();
            }
            if let (true, Some(w)) = (alive, self.hash_out.as_mut()) {
                use std::io::Write;
                let _ = w.write_all(csv_row(f as usize, &self.e.neutral_row()).as_bytes());
            }
            if !alive {
                if let Some(t) = self.to.as_mut() {
                    t.on_over(&self.e);
                }
                return false;
            }
            return true;
        }
        if let Some(t) = self.to.as_mut() {
            t.after_replay_tick(&self.e);
        }
        if self.evalbar.threatzones.lookahead_active() {
            let nh = if alive { self.e.neutral_row()[0] } else { 0 };
            let flags = crate::lookahead_worker::MSG_REPLAY_HOOK
                | crate::lookahead_worker::WorkerFrameMsg::pack_ports(
                    self.lookahead_ports.0,
                    self.lookahead_ports.1,
                );
            let msg = crate::lookahead_worker::WorkerFrameMsg::from_pads(
                f as i32,
                -1,
                nh,
                0,
                flags,
                &[melee_types::PADStatus::zeroed(); 4],
            );
            self.evalbar.threatzones.push_lookahead_frame(msg);
        }
        {
            let _s = melee_engine::arena::SysScope::enter();
            self.evalbar.observe(alive);
        }
        if let Some(fr) = melee_engine::gxbridge::take_frame() {
            self.frame = Some(fr);
            self.packed = melee_engine::gxbridge::shim().gx.packed.take();
        }
        // golden's loop: the tick on which the scene ends writes no row
        if let (true, Some(w)) = (alive, self.hash_out.as_mut()) {
            use std::io::Write;
            let _ = w.write_all(csv_row(f as usize, &self.e.neutral_row()).as_bytes());
        }
        let past_end = unsafe { crate::r_in() }.frame > self.last_frame + 600;
        if !alive || past_end {
            log(&format!("the replay ended at engine tick {} (replay frame {}){}", self.e.frames, unsafe { crate::r_in() }.frame, if past_end { ": past its last frame" } else { "" }));
            if let Some(w) = self.hash_out.as_mut() {
                use std::io::Write;
                let _ = w.flush();
            }
            self.evalbar.observe(false);
            self.end_age = Some(0);
            return false;
        }
        true
    }
}

impl SlpPlay {
    /// Takeover: build it once the match's two fighters exist, then act on the owner's chords.
    fn takeover_input(&mut self, st: &[melee_types::PADStatus]) {
        if self.to.is_none() && self.e.frames > 0 {
            if let Some((args, codes)) = self.to_pending.take() {
                let ports: Vec<usize> = (0..4).filter(|&p| melee_engine::sim::read_fighter(p).is_some()).collect();
                self.to = crate::takeover::Takeover::new(&args, &codes, &ports);
            }
        }
        let Some(t) = self.to.as_mut() else { return };
        let mut pad = t.pick_pad(st);
        let act = t.input(&mut pad, self.ctl.paused);
        self.own_pad = pad;
        use crate::takeover::Action;
        match act {
            Action::None => {}
            Action::TakeOver => {
                if self.end_age.is_none() {
                    if t.ready_to_take_over(self.ctl.paused) {
                        t.take_over(&mut self.e);
                        self.ctl.paused = false;
                    } else {
                        self.ctl.paused = true;
                    }
                }
            }
            Action::PickSwap => t.pick_swap(self.ctl.paused),
            Action::PickConfirm => {
                t.pick_confirm();
                if self.end_age.is_none() {
                    t.take_over(&mut self.e);
                }
                self.ctl.paused = false;
            }
            Action::Rewind => {
                t.rewind(&mut self.e);
                self.ctl.paused = false;
            }
            Action::Pause => {
                self.ctl.paused = !self.ctl.paused;
                t.on_pause(self.ctl.paused);
            }
            Action::Step => self.ctl.step += 1,
            Action::Seek(d) => {
                let now = self.e.frames as i64;
                let target = (now + d).max(1) as u32;
                if d < 0 {
                    self.seek_back_to(target);
                } else {
                    self.ctl.seek = Some(crate::replay_ctl::Seek::Tick(target as usize));
                }
            }
            Action::NextMoment => match t.next_moment_tick(&self.e) {
                Some(tk) => {
                    log(&format!("next lowlight: seek to engine tick {tk}"));
                    self.ctl.seek = Some(crate::replay_ctl::Seek::Tick(tk as usize));
                }
                None => log("next lowlight: none left"),
            },
        }
    }
}

impl SlpPlay {
    /// The sync check after a replay tick: each port's engine post-frame (x, y within 1 unit, percent within 0.5, stocks) against the
    /// recording's, as slpcheck compares; the first difference is logged once and shown in the mode label.
    fn check_sync(&mut self) {
        let Some(c) = self.sync.as_mut() else { return };
        let fr = unsafe { crate::r_in() }.frame;
        // from GO (frame 0): during the entry this engine's own recordings place the entry platform a frame apart
        if fr < 0 {
            return;
        }
        let mut bad = None;
        for &p in &c.ports {
            let Some(Some(r)) = c.posts[p].get((fr - c.first).max(0) as usize).filter(|_| fr >= c.first) else { continue };
            // not the action id: the capture point sees an action change one frame after the recording does
            let Some((_action, x, y, _facing, pct, stocks)) = crate::slpcheck::cap_post(p) else { continue };
            // a tolerance, not bit equality: this engine's own recordings carry small capture-point differences (the
            // entry platform's y on the first frames), which slpcheck reports but which do not make a replay untrue
            if (x - r.x).abs() > 1.0 || (y - r.y).abs() > 1.0 || (pct - r.percent).abs() > 0.5 || stocks != r.stocks {
                bad = Some((p, format!("x {x} y {y} {pct}% {stocks} stocks"), format!("x {} y {} {}% {} stocks", r.x, r.y, r.percent, r.stocks)));
                break;
            }
        }
        if let Some((p, ea, ra)) = bad {
            c.bad = Some(fr);
            log(&format!("OUT OF SYNC at replay frame {fr} (engine tick {}): port {} differs from the recording (engine {ea}, recorded {ra}); this playback is not trustworthy past here", self.e.frames, p + 1));
            let paused = self.ctl.paused;
            if let Some(t) = self.to.as_mut() {
                t.set_out_of_sync(fr, paused);
            }
        }
    }

    /// Takeover seek back: load the nearest snapshot at or before `target` and play forward to it (unpaced, hashed).
    fn seek_back_to(&mut self, target: u32) {
        let now = self.e.frames;
        let Some(t) = self.to.as_mut() else { return };
        if t.seek_back(&mut self.e, target) {
            let from = self.e.frames;
            while self.e.frames < target && self.step() {}
            log(&format!("takeover seek back to engine tick {} (from {now}, snapshot {from})", self.e.frames));
        }
    }
}

impl Drop for SlpPlay {
    fn drop(&mut self) {
        if let Some(t) = self.to.as_ref() {
            t.summary();
        }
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
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        pads.read(&mut st); // the replay's own inputs drive the match; the pads are read only to keep the queue drained
        crate::hang::beat();
        self.tick_no += 1;
        self.takeover_input(&st);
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
                // takeover keeps seek snapshots: backward seeks (window keys, --replay-ctl) go through them too
                let back = match s {
                    Seek::Rel(d) if d < 0 => Some((now as i64 + d).max(1) as usize),
                    _ => target.filter(|&t| t < now),
                };
                match (target.filter(|&t| t > now), back) {
                    (Some(t), _) => {
                        log(&format!("seek forward to engine tick {t}"));
                        while (self.e.frames as usize) < t && self.step() {}
                    }
                    (None, Some(b)) if self.to.as_ref().is_some_and(|t| !t.control) => self.seek_back_to(b as u32),
                    _ => log("seek back: a Slippi replay plays forward only"),
                }
            }
            self.ctl.apply_camera();
            for _ in 0..self.ctl.steps() {
                if self.threat_shots.front().is_some_and(|(tk, _)| self.e.frames as u64 >= *tk) {
                    break;
                }
                if !self.step() {
                    break;
                }
                if self.threat_shots.front().is_some_and(|(tk, _)| self.e.frames as u64 >= *tk) {
                    break;
                }
                if self.max_frames.is_some_and(|n| self.e.frames as u64 >= n) {
                    log(&format!("max frames reached at engine tick {}", self.e.frames));
                    if let Some(w) = self.hash_out.as_mut() {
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

    fn set_interp(&mut self, on: bool) {
        self.interp = on;
        melee_runtime::pose_capture::ON.store(on, std::sync::atomic::Ordering::Relaxed);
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
        p.evalbar = self.evalbar.view();
        p.livecoach = self.evalbar.coach_view();
        p.takeover = self.to.as_ref().map(|t| t.view());
        self.evalbar.threatzones.submit(&mut p.renderer);
        if let Some((f, a)) = self.evalbar.results_moments.own_frame(self.end_age.is_some(), false, 0) {
            p.renderer.set_ui(Some(f), a);
        }
        p.present_posed(&melee_engine::gxbridge::shim().gx.state, frame, pose, packed, self.interp.then_some(alpha));
        if self.end_age.is_some_and(|age| age >= 5) {
            if let Some(path) = self.results_shot.take() {
                let (w, h, px) = p.screenshot_window();
                match melee_platform::gfx::write_png(std::path::Path::new(&path), w, h, &px) {
                    Ok(()) => log(&format!("results moments shot: {path} ({w}x{h} at replay end)")),
                    Err(e) => log(&format!("results moments shot {path}: {e}")),
                }
            }
        }
        if let Some((at_tick, ref path)) = self.evalbar_shot {
            if self.e.frames as u64 >= at_tick {
                let (w, h, px) = p.screenshot_window();
                match melee_platform::gfx::write_png(std::path::Path::new(path), w, h, &px) {
                    Ok(()) => log(&format!("evalbar shot: {path} ({w}x{h} at engine tick {})", self.e.frames)),
                    Err(e) => log(&format!("evalbar shot {path}: {e}")),
                }
                self.evalbar_shot = None;
            }
        }
        while self.threat_shots.front().is_some_and(|(tk, _)| self.e.frames as u64 >= *tk) {
            if let Some((_tk, path)) = self.threat_shots.pop_front() {
                let (w, h, px) = p.screenshot_window();
                match melee_platform::gfx::write_png(std::path::Path::new(&path), w, h, &px) {
                    Ok(()) => log(&format!("threatzones shot: {path} ({w}x{h} at engine tick {})", self.e.frames)),
                    Err(e) => log(&format!("threatzones shot {path}: {e}")),
                }
            }
        }
        if self.threat_shots_exit && self.threat_shots.is_empty() {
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
            p.hud = lines;
        }
    }
}

/// `melee play --replay FILE.slp [--hash-out CSV] [--max-frames N] [--replay-stay] [--replay-paused | --replay-speed X | --replay-ctl ..]
/// [--no-audio] [window options]`.
pub fn play(args: &[String], path: &str) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let has = |k: &str| args.iter().any(|a| a == k);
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
    // takeover: the snapshots need the rollback allocator mode (as play.rs's seekable playback), set before the boot
    let takeover = crate::takeover::enabled(args);
    if takeover {
        crate::play_net::prepare_rollback_run();
        let _s = melee_engine::arena::GameScope::enter();
        let _ = melee_engine::gxbridge::shim();
    }
    // golden's setup, in golden's order: the mods, the sound, the replay (codes, seed, scene), the boot, the player
    if let Err(er) = crate::set_engine_mods(args) {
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
    let ctl = crate::replay_ctl::Ctl::from_args(args).unwrap_or_else(crate::replay_ctl::Ctl::new);
    log(&format!("{} frames, controls: {}", last_frame + 124, ctl.state()));
    let evalbar_shot = std::env::var("MELEE_EVALBAR_SHOT").ok().filter(|v| !v.trim().is_empty()).map(|v| {
        if let Some((t, p)) = v.split_once(',') {
            if let Ok(tk) = t.trim().parse::<u64>() {
                return (tk, p.trim().to_string());
            }
        }
        (600, v.trim().to_string())
    });
    let results_shot = std::env::var("MELEE_RESULTS_MOMENTS_SHOT").ok().filter(|v| !v.trim().is_empty());
    let mut threat_shots_vec: Vec<(u64, String)> = std::env::var("MELEE_THREATZONES_SHOTS")
        .ok()
        .map(|s| {
            s.split(',')
                .filter_map(|item| {
                    let (t, p) = item.trim().split_once('=')?;
                    Some((t.trim().parse::<u64>().ok()?, p.trim().to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    threat_shots_vec.sort_by_key(|x| x.0);
    let threat_shots_exit = !threat_shots_vec.is_empty()
        && std::env::var("MELEE_THREATZONES_SHOTS_EXIT").is_ok_and(|v| v.trim() == "1");
    let threat_shots: std::collections::VecDeque<(u64, String)> = threat_shots_vec.into();
    let mut evalbar = crate::evalbar::EvalBar::from_args(args);
    if evalbar.wants_codes() || evalbar.coach.wants_codes() {
        if let Ok(raw) = melee_data::slp::read_replay(path) {
            evalbar.set_match_codes(extract_slp_connect_codes(&raw), false);
        }
    }
    let lookahead_ports = evalbar.threatzones.resolve_ports_now().unwrap_or((0, 1));
    if evalbar.threatzones.lookahead_active() {
        let pd: u32 = if audio.is_some() {
            1
        } else {
            std::env::var("MELEE_ENGINE_PRE_DRAWS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1)
        };
        let spec = crate::lookahead_worker::MatchBootSpec {
            iso: iso.clone(),
            replay_slp: Some(path.to_string()),
            scenario: String::new(),
            seed,
            pre_draws: pd,
            codes_arg: None,
            sim_view: melee_engine::view::sim_view(),
            local_port: lookahead_ports.0,
            opp_port: lookahead_ports.1,
            r_me: 1500.0,
            r_opp: 1500.0,
            follow_args: Vec::new(),
        };
        let _ = evalbar.threatzones.ensure_lookahead_started(&spec);
    }
    let game = SlpPlay {
        e,
        presenter: None,
        frame: None,
        packed: None,
        audio,
        ctl,
        tick_no: 0,
        end_age: None,
        stay: has("--replay-stay"),
        last_frame,
        hash_out,
        interp: false,
        quit: false,
        failed: None,
        live,
        max_frames: get("--max-frames").and_then(|v| v.parse().ok()),
        pcheck: [0; 4],
        evalbar,
        evalbar_shot,
        results_shot,
        threat_shots,
        threat_shots_exit,
        lookahead_ports,
        own_pad: melee_types::PADStatus::zeroed(),
        to: None,
        to_pending: takeover.then(|| (args.to_vec(), melee_data::slp::read_replay(path).map(|raw| takeover_codes(&raw)).unwrap_or_default())),
        sync: takeover.then(|| sync_check(path)).flatten(),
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
