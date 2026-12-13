//! `melee://` links in the running game (the play flow's half; the CLI, the queue and the listener are crate::links).
//!
//! Each tick, before the settings overlay's input: the first tick starts the link listener; a finished background job
//! (a replay search or a download) relaunches into the replay; else the next queued link is taken:
//! * View (`replay?sha256=`, `recap/`): acted on at once;
//! * Network (`spectate`, `ladder/set`) and Download (`replay?url=`, unless the host is melee.rs): the confirmation
//!   below opens first, naming who and what. A / Enter = yes, B / Escape = no, no answer in 30 s = no.
//!
//! The confirmation is this file's own minimal modal (as the online wait screen: a box and lines drawn after the UI
//! frame, on the MODAL layer): the game has no generic confirmation dialog to reuse. While it is open it owns the pads:
//! the game gets neutral pads (an edge press is needed, so a button held when it opened answers nothing).
//! Links are refused during an online session, a replay, a spectate or a synctest (the pads must not be taken there).
//!
//! What each verb does now: a replay (by hash or Slippi game id) or a download relaunches into the replay player with
//! the link's frames (`browser.rs` relaunch, as the browser's Replays tab); `recap` and `ladder/set` fetch the
//! document from melee.rs in the background (ladder_api.rs; a `real-net` build) and show it on a minimal screen of
//! this file's own (the confirmation's box: a title, the lines, "B / Esc: close"; it owns the pads while up);
//! `spectate?code=` asks our own ladder relay first (ladder_relay.rs: the ladder site maps the code to a live set anyone
//! may watch, and its frames play here as a live replay); on a 404 or an error it falls back to
//! Hero's "Watch live": Slippi has no public connect code -> stream lookup (a viewer gets only
//! the broadcasts sent to their own Spectator ID), so after the confirmation a screen says how to watch the player in
//! the Slippi Launcher's Spectate tab, and a background job waits for the game file the Launcher writes into its
//! Spectate folder, then relaunches into it as a live replay (slp_play live mode). B / Escape stops the wait. The
//! fallback opens no connection (links.rs `wait_for_live`).
use super::{RetailPlay, SysHeap};
use melee_links::{Link, Range};
use melee_modhost::ui::cmd::{self as cmd, Batch};
use melee_platform::pad::*;
use melee_platform::PadSystem;
use melee_types::PADStatus;
use std::time::{Duration, Instant};

fn log(m: &str) {
    eprintln!("links: {m}");
}

/// How long the confirmation waits for an answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
/// How long a status line stays up (ticks).
const STATUS_TICKS: u32 = 240;

struct Prompt {
    link: Link,
    opened: Instant,
}

/// What a background job produced.
enum Done {
    /// a replay to play at the job's range
    Replay(std::path::PathBuf),
    /// a screen to show: title, lines
    Screen(String, Vec<String>),
    /// `spectate?code=` found the player live on the ladder relay: its first frames are in the file (ladder_relay.rs)
    LiveRelay(std::path::PathBuf, crate::ladder_relay::LiveSet),
    /// `spectate?code=` is not on the ladder relay (404, an error, a refused URL): the Spectate folder wait instead
    Fallback(melee_links::ConnectCode, String),
}

/// A background job: a replay search or a download (then the replay at `range`), or a ladder API fetch (a screen).
struct Job {
    what: &'static str,
    rx: std::sync::mpsc::Receiver<Result<Done, String>>,
    range: Range,
    /// set to end a job that waits (the spectate folder watch) when its screen is closed
    stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

/// The link screen (a recap, a ladder set): up until B / Escape (or A / Enter).
struct Screen {
    title: String,
    lines: Vec<String>,
}

#[derive(Default)]
pub struct Host {
    started: bool,
    prompt: Option<Prompt>,
    job: Option<Job>,
    screen: Option<Screen>,
    status: Option<(String, u32)>,
    /// pad buttons and keys of the previous tick (edges)
    prev: [u16; 4],
    prev_keys: (bool, bool),
    /// Per port: buttons held when a confirmation or a screen let the pads go (the answer's A / B): kept from the game
    /// until released, so the answer never becomes a press in the match underneath (as the settings overlay's close).
    swallow: [u16; 4],
    own: Option<(Batch, melee_gx::ui::Atlas)>,
    shown: bool,
}

impl RetailPlay {
    /// A confirmation or a link screen is up: [`RetailPlay::link_input`] takes every pad this tick.
    pub(super) fn link_owns_pads(&self) -> bool {
        self.links.prompt.is_some() || self.links.screen.is_some()
    }

    /// The buttons [`RetailPlay::link_input`] kept from the game this tick (held from an answer, until released).
    pub(super) fn link_swallow(&self) -> [u16; 4] {
        self.links.swallow
    }

    /// The link tick (see the module doc). `live`: this tick's controller pads; `four`: what the game gets.
    pub(super) fn link_input(&mut self, pads: &PadSystem, live: &[PADStatus; 4], four: &mut [PADStatus; 4]) {
        let _h = SysHeap::enter();
        if !self.links.started {
            self.links.started = true;
            if self.headless && std::env::var_os("MELEE_LINK_IPC").is_none() {
                // a headless run (tests, warm-up) takes no links unless a test names the endpoint
            } else {
                crate::links::start_listener();
            }
        }
        if let Some((_, t)) = self.links.status.as_mut() {
            *t = t.saturating_sub(1);
            if *t == 0 {
                self.links.status = None;
            }
        }
        // edges of A / B on any connected port, Enter / Escape on the focused window
        let mut ed = 0u16;
        for p in 0..4 {
            if live[p].err == PAD_ERR_NONE {
                ed |= live[p].button & !self.links.prev[p];
            }
            self.links.prev[p] = live[p].button;
        }
        // the answer's buttons stay the prompt's until released (a replay feed is never masked)
        let owns = self.link_owns_pads();
        for p in 0..4 {
            if owns {
                self.links.swallow[p] = live[p].button;
            } else {
                self.links.swallow[p] &= live[p].button;
                if self.feed.is_none() {
                    four[p].button &= !self.links.swallow[p];
                } else {
                    self.links.swallow[p] = 0;
                }
            }
        }
        let keys = (pads.focused && pads.keys_down.contains(&winit::keyboard::KeyCode::Enter), pads.focused && pads.keys_down.contains(&winit::keyboard::KeyCode::Escape));
        let (enter, esc) = (keys.0 && !self.links.prev_keys.0, keys.1 && !self.links.prev_keys.1);
        self.links.prev_keys = keys;
        if let Some(pr) = self.links.prompt.as_ref() {
            // the prompt owns the pads
            for f in four.iter_mut() {
                let err = f.err;
                *f = PADStatus::zeroed();
                f.err = err;
            }
            let yes = ed & PAD_BUTTON_A != 0 || enter;
            let no = ed & PAD_BUTTON_B != 0 || esc || pr.opened.elapsed() >= ANSWER_WITHIN;
            if yes || no {
                let pr = self.links.prompt.take().unwrap();
                log(&format!("confirmation for {}: {}", pr.link.verb(), if yes { "yes" } else { "no" }));
                if yes {
                    self.link_act(pr.link);
                } else {
                    self.link_status("Link cancelled.");
                }
            }
            return;
        }
        if self.links.screen.is_some() {
            // the screen owns the pads too
            for f in four.iter_mut() {
                let err = f.err;
                *f = PADStatus::zeroed();
                f.err = err;
            }
            if ed & (PAD_BUTTON_A | PAD_BUTTON_B) != 0 || enter || esc {
                log("screen closed");
                self.links.screen = None;
                if let Some(stop) = self.links.job.as_ref().and_then(|j| j.stop.clone()) {
                    // the screen of a waiting job (the spectate folder watch): closing it ends the wait
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.links.job = None;
                    self.link_status("Stopped waiting for the broadcast.");
                }
                return;
            }
            if self.links.job.as_ref().is_some_and(|j| j.stop.is_some()) {
                self.link_poll_job();
            }
            return;
        }
        if self.links.job.is_some() {
            self.link_poll_job();
            return;
        }
        let Some(uri) = crate::links::take() else { return };
        let link = match melee_links::parse(&uri) {
            Ok(l) => l,
            Err(e) => {
                log(&format!("{e}"));
                return;
            }
        };
        if !self.browser_offline() {
            log(&format!("{} link refused: an online session, replay or spectate is running", link.verb()));
            return;
        }
        log(&format!("link: {} ({:?}): {}", link.verb(), link.safety(), link.describe()));
        if link.needs_confirmation() {
            log(&format!("confirmation open: {}", link.describe()));
            self.links.prompt = Some(Prompt { link, opened: Instant::now() });
        } else {
            self.link_act(link);
        }
    }

    /// Take a finished background job's result: a replay to play, a screen to show, or an error line.
    fn link_poll_job(&mut self) {
        let Some(j) = self.links.job.as_ref() else { return };
        match j.rx.try_recv() {
            Ok(r) => {
                let j = self.links.job.take().unwrap();
                match r {
                    Ok(Done::Screen(title, lines)) => {
                        log(&format!("{}: done, screen \"{title}\" ({} lines)", j.what, lines.len()));
                        self.links.status = None;
                        self.links.screen = Some(Screen { title, lines });
                    }
                    Ok(Done::Replay(path)) => {
                        log(&format!("{}: done, playing the replay", j.what));
                        self.links.screen = None;
                        let extra = crate::links::replay_extra(&path, &j.range);
                        self.relaunch(&extra, None, false, "a melee:// replay");
                    }
                    Ok(Done::LiveRelay(path, live)) => {
                        log(&format!("{}: live set {}, playing it", j.what, live.arg()));
                        self.links.screen = None;
                        let extra = crate::ladder_relay::replay_extra(&path, live);
                        self.relaunch(&extra, None, false, "a melee:// live set");
                    }
                    Ok(Done::Fallback(code, why)) => {
                        log(&format!("{}: not on the ladder relay ({why}); the Slippi Launcher's Spectate folder instead", j.what));
                        self.links.screen = None;
                        self.link_spectate_folder(code);
                    }
                    Err(e) => {
                        log(&format!("{}: {e}", j.what));
                        self.links.screen = None;
                        self.link_status(&e);
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.links.job = None;
            }
        }
    }

    fn link_status(&mut self, text: &str) {
        self.links.status = Some((text.to_string(), STATUS_TICKS));
        self.ui_status(1, text);
    }

    /// Fetch a ladder API document in the background; the job shows it as a screen.
    fn link_fetch(&mut self, what: &'static str, path: String, fallback: String, loading: &str) {
        let (tx, rx) = std::sync::mpsc::channel();
        log(&format!("{what}: GET {}{path}", crate::ladder_api::HOST));
        let spawned = std::thread::Builder::new().name("melee-links-api".into()).spawn(move || {
            let r = crate::ladder_api::get(&path).map(|j| {
                let (t, l) = crate::ladder_api::lines(&j, &fallback);
                Done::Screen(t, l)
            });
            let _ = tx.send(r);
        });
        match spawned {
            Ok(_) => {
                self.links.job = Some(Job { what, rx, range: Range::default(), stop: None });
                self.links.status = Some((loading.to_string(), STATUS_TICKS * 10));
            }
            Err(e) => self.link_status(&format!("{what}: {e}")),
        }
    }

    /// Act on a link (a View link at once, the others after a yes).
    fn link_act(&mut self, link: Link) {
        match link {
            Link::Replay { sel, range } => {
                let (tx, rx) = std::sync::mpsc::channel();
                let dirs = crate::links::replay_dirs();
                let spawned = std::thread::Builder::new().name("melee-links-find".into()).spawn(move || {
                    let _ = tx.send(crate::links::find_replay(&sel, &dirs).map(Done::Replay));
                });
                match spawned {
                    Ok(_) => {
                        self.links.job = Some(Job { what: "replay search", rx, range, stop: None });
                        self.links.status = Some(("Looking for the replay...".into(), STATUS_TICKS));
                    }
                    Err(e) => self.link_status(&format!("replay search: {e}")),
                }
            }
            Link::ReplayDownload { url, sha256, range } => {
                let (tx, rx) = std::sync::mpsc::channel();
                let dir = crate::links::replay_dirs().into_iter().next().unwrap_or_else(|| "Replays".into());
                let host = url.host().to_string();
                let spawned = std::thread::Builder::new().name("melee-links-dl".into()).spawn(move || {
                    let _ = tx.send(crate::links::download(&url, sha256, &dir).map(Done::Replay));
                });
                match spawned {
                    Ok(_) => {
                        self.links.job = Some(Job { what: "replay download", rx, range, stop: None });
                        self.links.status = Some((format!("Downloading the replay from {host}..."), STATUS_TICKS * 10));
                    }
                    Err(e) => self.link_status(&format!("download: {e}")),
                }
            }
            Link::Recap(id) => {
                let path = crate::ladder_api::recap_path(&id);
                let fallback = format!("Recap {}", id.as_str());
                self.link_fetch("recap fetch", path, fallback, "Loading the recap from melee.rs...");
            }
            Link::LadderSet(s) => {
                let path = crate::ladder_api::set_path(&s);
                let fallback = format!("Ladder set {}", s.link_form());
                self.link_fetch("ladder set fetch", path, fallback, "Loading the set from melee.rs...");
            }
            // first our own ladder relay (ladder_relay.rs): the ladder site maps the code to a live set anyone may
            // watch; a 404 or an error falls back to the Slippi Launcher's Spectate folder (link_spectate_folder)
            Link::Spectate(c) => {
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let (tx, rx) = std::sync::mpsc::channel();
                let dir = crate::links::replay_dirs().into_iter().next().unwrap_or_else(|| "Replays".into()).join("links");
                let (code, st) = (c.clone(), stop.clone());
                let spawned = std::thread::Builder::new().name("melee-links-relay".into()).spawn(move || {
                    let base = crate::ladder_api::base();
                    let r = match crate::ladder_relay::job(&code, &base, &dir, &st, crate::links::SPECTATE_WAIT) {
                        crate::ladder_relay::Outcome::Live { path, live } => Done::LiveRelay(path, live),
                        crate::ladder_relay::Outcome::Fallback(why) => Done::Fallback(code, why),
                    };
                    let _ = tx.send(Ok(r));
                });
                match spawned {
                    Ok(_) => {
                        log("spectate: looking the code up on the ladder relay");
                        self.links.job = Some(Job { what: "spectate lookup", rx, range: Range::default(), stop: Some(stop) });
                        let who = c.display();
                        self.links.screen = Some(Screen {
                            title: format!("Spectate {who}"),
                            lines: vec![format!("Looking for {who}'s live set on {}...", crate::ladder_api::HOST), "It plays here as soon as a game is on.".into()],
                        });
                    }
                    Err(e) => {
                        log(&format!("spectate: {e}; the Spectate folder instead"));
                        self.link_spectate_folder(c);
                    }
                }
            }
        }
    }

    /// `spectate?code=` without the ladder relay. Slippi cannot look a broadcast up by connect code (melee-links.md,
    /// "spectate?code="): the player watches it in the Slippi Launcher, which writes it into its Spectate folder, and
    /// the game plays the new file live.
    fn link_spectate_folder(&mut self, c: melee_links::ConnectCode) {
        {
            {
                let Some(dir) = crate::links::spectate_dir() else {
                    log("spectate: no Slippi Launcher Spectate folder (no HOME, no setting)");
                    self.link_status("Watch this player in the Slippi Launcher's Spectate tab (no Spectate folder found here).");
                    return;
                };
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let (tx, rx) = std::sync::mpsc::channel();
                let (d, st) = (dir.clone(), stop.clone());
                let spawned = std::thread::Builder::new().name("melee-links-live".into()).spawn(move || {
                    let r = crate::links::wait_for_live(&d, crate::links::SPECTATE_WAIT, Duration::from_millis(500), &st);
                    let _ = tx.send(r.map(Done::Replay));
                });
                match spawned {
                    Ok(_) => {
                        log("spectate: waiting for a game file in the Slippi Launcher's Spectate folder");
                        self.links.job = Some(Job { what: "spectate wait", rx, range: Range::default(), stop: Some(stop) });
                        let who = c.display();
                        let mins = crate::links::SPECTATE_WAIT.as_secs() / 60;
                        self.links.screen = Some(Screen {
                            title: format!("Spectate {who}"),
                            lines: vec![
                                "Slippi cannot find a broadcast by connect code.".into(),
                                format!("1. Give {who} your Spectator ID (Slippi Launcher, Spectate tab)."),
                                format!("2. When {who} broadcasts to you, click Watch there."),
                                format!("The game plays it here as it arrives (waiting {mins} minutes)."),
                                format!("Spectate folder: {}", crate::ladder_api::clean(&dir.display().to_string(), 72)),
                            ],
                        });
                    }
                    Err(e) => self.link_status(&format!("spectate: {e}")),
                }
            }
        }
    }
}

impl Host {
    /// The confirmation (or a status line), over everything, after the UI layer's frame. Nothing while neither is up.
    pub(super) fn draw(&mut self, r: &mut melee_gx::render::Renderer, ui_set: bool) {
        let _h = SysHeap::enter();
        let lines: Vec<(String, i32, u32)> = match (&self.prompt, &self.status) {
            (None, _) if self.screen.is_some() => {
                let sc = self.screen.as_ref().unwrap();
                let mut v = vec![(sc.title.clone(), 3, 0xFFFF_FFFF)];
                v.extend(sc.lines.iter().map(|l| (l.clone(), 0, 0xE0E0_E0FF)));
                v.push(("B / Esc: close".into(), 0, 0xFFD0_60FF));
                v
            }
            (Some(p), _) => {
                let why = match p.link.safety() {
                    melee_links::Safety::Network => "This connects to other players or an online service.".to_string(),
                    _ => "This downloads a file into your replay folder.".to_string(),
                };
                vec![
                    ("Open this melee:// link?".into(), 3, 0xFFFF_FFFF),
                    (p.link.describe(), 0, 0xFFFF_FFFF),
                    (why, 0, 0xC0C0_C0FF),
                    ("A / Enter: yes      B / Esc: no".into(), 0, 0xFFD0_60FF),
                ]
            }
            (None, Some((s, _))) => vec![(s.clone(), 0, 0xFFFF_FFFF)],
            (None, None) => {
                if std::mem::take(&mut self.shown) && !ui_set {
                    if let Some(o) = self.own.as_mut() {
                        r.set_ui(None, &mut o.1);
                    }
                }
                return;
            }
        };
        let o = self.own.get_or_insert_with(|| (Batch::with_capacity(512), melee_gx::ui::Atlas::new()));
        o.0.begin();
        let mut p = cmd::Pen::new(0xFFFF);
        p.layer = cmd::LAYER_MODAL;
        let w = lines.iter().map(|(t, role, _)| o.1.measure(t, cmd::style(*role))).fold(0.0f32, f32::max).ceil().min(600.0) + 48.0;
        let h: f32 = lines.iter().map(|(_, role, _)| cmd::style(*role).size + 6.0).sum::<f32>() + 28.0;
        let (x, y) = (320.0 - w * 0.5, 240.0 - h * 0.5);
        o.0.rect(&p, &o.1, x, y, w, h, 0x0000_00D0, 0.0);
        let mut ty = y + 14.0;
        for (t, role, rgba) in &lines {
            o.0.text(&p, &o.1, 320.0, ty, *role, *rgba, cmd::ALIGN_CENTER, 0.0, t);
            ty += cmd::style(*role).size + 6.0;
        }
        o.0.finish(false);
        self.shown = true;
        r.set_ui(Some(&o.0.frame), &mut o.1);
    }
}
