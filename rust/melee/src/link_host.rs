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
//! `spectate` still has no code -> address lookup: it logs a TODO and shows "not available yet" after the
//! confirmation.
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
}

/// A background job: a replay search or a download (then the replay at `range`), or a ladder API fetch (a screen).
struct Job {
    what: &'static str,
    rx: std::sync::mpsc::Receiver<Result<Done, String>>,
    range: Range,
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
    own: Option<(Batch, melee_gx::ui::Atlas)>,
    shown: bool,
}

impl RetailPlay {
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
            }
            return;
        }
        if let Some(j) = self.links.job.as_ref() {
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
                            let extra = crate::links::replay_extra(&path, &j.range);
                            self.relaunch(&extra, None, false, "a melee:// replay");
                        }
                        Err(e) => {
                            log(&format!("{}: {e}", j.what));
                            self.link_status(&e);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.links.job = None;
                }
            }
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
                self.links.job = Some(Job { what, rx, range: Range::default() });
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
                        self.links.job = Some(Job { what: "replay search", rx, range });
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
                        self.links.job = Some(Job { what: "replay download", rx, range });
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
            // TODO(melee-links): spectating by connect code needs a Slippi spectate lookup by code (slippi_spectate.rs
            // takes an address); none exists yet
            Link::Spectate(c) => {
                log(&format!("TODO spectate {}: no spectate-by-code yet", c.display()));
                self.link_status("Spectating by connect code is not available in this build yet.");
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
