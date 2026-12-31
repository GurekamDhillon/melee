//! `melee://` links in the game (the standard and its parser: the `melee_links` crate, docs/rust-port/notes/melee-links.md).
//!
//! ```text
//! melee --link "melee://v1/..."            the OS hands a clicked link over (exactly one argument)
//! melee replay --sha256 H [--start N] [--end N] [--t 1m23s] [-- play options]
//! melee replay --session ID --game N [--tb N] [...]
//! melee replay --url https://... [--sha256 H] [...]
//! melee ladder --set mrs:ID | melee recap --share ID | melee spectate --code TAG-123
//! melee --register-links | --unregister-links     opt-in OS registration (Linux .desktop + xdg-mime / Windows HKCU)
//! ```
//!
//! A link and the named flags build the same `melee_links::Link`; only that typed value is acted on here. Nothing from
//! a link reaches a shell, a command line or a file path: the replay file is found by its hash in the player's own
//! replay folders, and a download is saved under a name made from its hash.
//!
//! * If a copy is already running (`melee play`, the retail flow), the link goes to it over local IPC
//!   (`melee_links::ipc`) and this process exits. The running copy re-parses it, takes at most one link a second, and
//!   queues it ([`push`]); the game acts on it in `retail_flow/link_host.rs`.
//! * Otherwise this process acts: a View replay link plays the replay at once (`play --replay F --replay-seek mS
//!   --replay-end E`); any other link boots the game (as a double-click does, or `play` with `GW_ISO_VANILLA`) with
//!   the link queued, and the game shows the confirmation for Network / Download links.
use melee_links::{ipc, HttpsUrl, Link, Range, ReplaySel, Sha256};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn log(m: &str) {
    eprintln!("links: {m}");
}

/// Links waiting for the game, as canonical link text (re-parsed when taken). Host state on the system heap: never in
/// the arena a rollback load rewinds (melee_engine::arena::SysStatic).
static INBOX: melee_engine::arena::SysStatic<std::collections::VecDeque<String>> = melee_engine::arena::SysStatic::new(std::collections::VecDeque::new);
/// Links queued beyond this are dropped (the rate limit keeps it far below).
const INBOX_MAX: usize = 4;

pub fn push(uri: String) -> bool {
    INBOX.with(|q| {
        if q.len() >= INBOX_MAX {
            return false;
        }
        q.push_back(uri);
        true
    })
}

pub fn take() -> Option<String> {
    INBOX.with(|q| q.pop_front())
}

/// Whether `args` is one of this module's commands.
pub fn is_cmd(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("--link" | "--register-links" | "--unregister-links" | "replay" | "ladder" | "recap") => true,
        // `melee spectate TARGET` (play --spectate) stays; `spectate --code` is the link verb
        Some("spectate") => args.get(1).is_some_and(|a| a == "--code"),
        _ => false,
    }
}

pub fn cli(args: &[String]) -> ExitCode {
    match args[0].as_str() {
        "--register-links" => register(true),
        "--unregister-links" => register(false),
        "--link" => {
            // exactly one argument: a link that broke the OS's quoting cannot smuggle play options in
            if args.len() != 2 {
                crate::dblclick::say("melee --link takes exactly one argument (the link)");
                return ExitCode::from(2);
            }
            match melee_links::parse(&args[1]) {
                Ok(l) => run(l, Vec::new()),
                Err(e) => {
                    crate::dblclick::say(&e.to_string());
                    ExitCode::from(2)
                }
            }
        }
        _ => {
            // named flags, then `--` and play options (a local command line, never a link)
            let cut = args.iter().position(|a| a == "--").unwrap_or(args.len());
            match melee_links::from_flags(&args[..cut]) {
                Ok(l) => run(l, args.get(cut + 1..).unwrap_or(&[]).to_vec()),
                Err(e) => {
                    eprintln!("melee: {e}");
                    ExitCode::from(2)
                }
            }
        }
    }
}

fn run(link: Link, play_opts: Vec<String>) -> ExitCode {
    let uri = link.to_uri();
    log(&format!("{} ({:?}): {}", link.verb(), link.safety(), link.describe()));
    match ipc::forward(&uri) {
        Ok(ipc::Sent::Reply(r)) => {
            log(&format!("forwarded to the running copy: {r}"));
            return if r.starts_with("ok") { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Ok(ipc::Sent::NoServer) => {}
        Err(e) => log(&format!("forwarding failed ({e}); acting here")),
    }
    let base = match base_play_args(play_opts) {
        Ok(a) => a,
        Err(c) => return c,
    };
    crate::nucleus::installed::start(&base, true);
    match &link {
        // View: at once, no game menus first
        Link::Replay { sel, range } => match find_replay(sel, &replay_dirs()) {
            Ok(p) => {
                log(&format!("playing {}", p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
                let args = replay_args(base, &p, range);
                crate::slippi_menus::settle(&args);
                crate::play::play(&args)
            }
            Err(e) => {
                crate::dblclick::say(&e);
                ExitCode::FAILURE
            }
        },
        _ => {
            push(uri);
            crate::slippi_menus::settle(&base);
            crate::play::play(&base)
        }
    }
}

/// The `play` arguments a link starts the game with: the CLI's own play options; else `play` alone when
/// GW_ISO_VANILLA names the disc; else the double-click setup (dblclick.rs: iso-path.txt, settings.txt, defaults).
fn base_play_args(play_opts: Vec<String>) -> Result<Vec<String>, ExitCode> {
    if play_opts.is_empty() && !std::env::var_os("GW_ISO_VANILLA").is_some_and(|v| !v.is_empty()) {
        return match crate::dblclick::prepare() {
            crate::dblclick::Outcome::Play(a) => Ok(a),
            crate::dblclick::Outcome::Stop(c) => Err(ExitCode::from(c)),
        };
    }
    let mut a = vec!["play".to_string()];
    a.extend(play_opts.into_iter().skip_while(|x| x == "play"));
    // the player's settings.cfg and card, as `melee play` itself (main.rs asked for the link's arguments)
    crate::data_home::apply(&a);
    Ok(a)
}

/// `play --replay F` plus the link's frames: `--replay-seek mS` (match frame S) and `--replay-end E` (pause there).
pub fn replay_args(mut base: Vec<String>, path: &Path, range: &Range) -> Vec<String> {
    base.extend(replay_extra(path, range));
    base
}

pub fn replay_extra(path: &Path, range: &Range) -> Vec<String> {
    let mut a = vec!["--replay".to_string(), path.display().to_string()];
    if let Some(s) = range.start.filter(|&s| s > 0) {
        a.extend(["--replay-seek".to_string(), format!("m{s}")]);
    }
    if let Some(e) = range.end {
        a.extend(["--replay-end".to_string(), e.to_string()]);
    }
    a
}

// ---------------------------------------------------------------------------------------------------------------
// replay folders

/// The player's replay folders: `slp_dir` (MELEE_SLP_DIR / settings.cfg, default `Replays`) and any in `link_replay_dirs`
/// (settings.cfg / MELEE_LINK_REPLAY_DIRS, `;`-separated).
pub fn replay_dirs() -> Vec<PathBuf> {
    let mut v = vec![PathBuf::from(crate::cfg::text("slp_dir").unwrap_or_else(|| "Replays".into()))];
    if let Some(more) = crate::cfg::text("link_replay_dirs") {
        v.extend(more.split(';').map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from));
    }
    v
}

/// Replay files the search reads, at most: a guard against a folder that is not a replay folder.
const MAX_FILES: usize = 200_000;
/// Folder depth (Slippi's monthly subfolders and a couple more).
const MAX_DEPTH: usize = 4;
/// The largest replay read.
pub const MAX_REPLAY_BYTES: u64 = 64 << 20;

/// The `.slp` / `.slpz` files under `dirs`, newest first (symlinked folders are not followed).
pub fn replay_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
    let mut seen = std::collections::HashSet::new(); // one of `dirs` may be inside another
    while let Some((d, depth)) = stack.pop() {
        if !seen.insert(d.canonicalize().unwrap_or_else(|_| d.clone())) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if out.len() >= MAX_FILES {
                return out.into_iter().map(|x| x.1).collect();
            }
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((p, depth + 1));
                }
            } else if ft.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("slp") || x.eq_ignore_ascii_case("slpz")) {
                let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                out.push((t, p));
            }
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|x| x.1).collect()
}

/// A replay's `.slp` bytes (an `.slpz` decompressed), capped.
pub fn slp_bytes(p: &Path) -> Option<Vec<u8>> {
    if std::fs::metadata(p).ok()?.len() > MAX_REPLAY_BYTES {
        return None;
    }
    let d = std::fs::read(p).ok()?;
    if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("slpz")) {
        melee_data::slp::to_slp(d).ok()
    } else {
        Some(d)
    }
}

pub fn sha256(d: &[u8]) -> Sha256 {
    let h = ring::digest::digest(&ring::digest::SHA256, d);
    let mut o = [0u8; 32];
    o.copy_from_slice(h.as_ref());
    Sha256(o)
}

/// A replay file's link hash (the `.slp` bytes'; an `.slpz` hashed as the `.slp` it holds).
pub fn replay_hash(p: &Path) -> Option<Sha256> {
    slp_bytes(p).map(|d| sha256(&d))
}

#[cfg(test)]
pub fn replay_files_for_bench(dirs: &[PathBuf]) -> Vec<PathBuf> {
    replay_files(dirs)
}

/// Find the replay a View link names in `dirs`.
pub fn find_replay(sel: &ReplaySel, dirs: &[PathBuf]) -> Result<PathBuf, String> {
    find_replay_in(sel, dirs, &crate::replay_index::path())
}

/// [`find_replay`] with the hash index at `index`.
pub fn find_replay_in(sel: &ReplaySel, dirs: &[PathBuf], index: &Path) -> Result<PathBuf, String> {
    let t = std::time::Instant::now();
    let files = replay_files(dirs);
    let n = files.len();
    let mut how = String::new();
    let hit = match sel {
        ReplaySel::Sha256(h) => {
            // the hash index (replay_index.rs): only new or changed files are read
            let (hit, st) = crate::replay_index::find(h, &files, index, replay_hash);
            how = format!(" (index: {} cached, {} hashed, {} pruned)", st.cached, st.hashed, st.pruned);
            hit
        }
        ReplaySel::Game(g) => files.into_iter().find(|p| {
            slp_bytes(p).and_then(|d| melee_data::slp::parse(&d, false).ok()).and_then(|s| s.match_id).is_some_and(|(m, game, tb)| m == g.session() && game == g.game && tb == g.tb)
        }),
    };
    log(&format!("searched {n} replays in {} folder(s) in {} ms{how}: {}", dirs.len(), t.elapsed().as_millis(), if hit.is_some() { "found" } else { "not found" }));
    hit.ok_or_else(|| match sel {
        ReplaySel::Sha256(h) => format!("Replay {} is not in your replay folders.", &h.hex()[..12]),
        ReplaySel::Game(g) => format!("Slippi game {} game {} is not in your replay folders.", g.session(), g.game),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// download

/// The largest download accepted (the shared cap, `melee_core::inlimits::HTTP_REPLAY_LINK`).
pub const MAX_DOWNLOAD: usize = melee_core::inlimits::HTTP_REPLAY_LINK.max_body;
/// Connect timeout and per-read timeout (the whole download is under the cap's deadline too).
const DL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Fetch `url` over HTTPS, check it is a replay and (when given) that its hash is `sha`, and save it as
/// `<dir>/links/<sha256>.slp`. A hash mismatch saves nothing.
pub fn download(url: &HttpsUrl, sha: Option<Sha256>, dir: &Path) -> Result<PathBuf, String> {
    let start = std::time::Instant::now();
    let s = melee_net::https::connect(url.host(), url.port(), DL_TIMEOUT)?;
    download_over_caps(s, url, sha, dir, &melee_core::inlimits::HTTP_REPLAY_LINK, start)
}

/// [`download`] over an already connected stream (the tests' loopback server).
pub fn download_over(s: impl std::io::Read + std::io::Write, url: &HttpsUrl, sha: Option<Sha256>, dir: &Path) -> Result<PathBuf, String> {
    download_over_caps(s, url, sha, dir, &melee_core::inlimits::HTTP_REPLAY_LINK, std::time::Instant::now())
}

/// [`download_over`] under `caps`, the deadline counted from `start`: a declared length over the body cap is refused
/// before the body, a body without one is stopped at the cap, and the whole answer must arrive within the deadline.
pub fn download_over_caps(mut s: impl std::io::Read + std::io::Write, url: &HttpsUrl, sha: Option<Sha256>, dir: &Path, caps: &melee_core::inlimits::HttpCaps, start: std::time::Instant) -> Result<PathBuf, String> {
    // HTTP/1.0: the server closes when done (a chunked answer is still read, under the same caps)
    let req = format!("GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: melee-links/1\r\nAccept: application/octet-stream\r\nConnection: close\r\n\r\n", url.path(), url.host());
    s.write_all(req.as_bytes()).map_err(|e| format!("{}: {e}", url.host()))?;
    let a = melee_core::inlimits::read_http_answer(&mut s, caps, start, &mut |_, _| false).map_err(|e| match e {
        melee_core::inlimits::HttpErr::TooLarge { .. } => format!("{}: larger than {} MB ({e})", url.host(), caps.max_body >> 20),
        e => format!("{}: {e}", url.host()),
    })?;
    if a.status != 200 {
        return Err(format!("{}: HTTP {} (redirects are not followed)", url.host(), a.status));
    }
    let body = &a.body[..];
    // a .slp, or an .slpz decompressed to one; anything else is refused
    let slp = melee_data::slp::to_slp(body.to_vec()).ok().filter(|d| d.starts_with(b"{U\x03raw")).ok_or("the download is not a Slippi replay")?;
    let got = sha256(&slp);
    if let Some(want) = sha {
        if got != want {
            return Err(format!("hash mismatch: expected {}, got {}; nothing saved", &want.hex()[..12], &got.hex()[..12]));
        }
    }
    let dest = dir.join("links").join(format!("{}.slp", got.hex()));
    melee_core::files::replace(&dest, &slp, false).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest)
}

// ---------------------------------------------------------------------------------------------------------------
// the running copy's listener

/// Start listening for forwarded links (once per process). A copy that finds another copy listening retries every
/// 2 s, so it takes over when that one ends.
pub fn start_listener() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(ep) = ipc::endpoint() else {
            log("no XDG_RUNTIME_DIR: links are not forwarded to this copy");
            return;
        };
        let r = std::thread::Builder::new().name("melee-links".into()).spawn(move || {
            let mut said_busy = false;
            loop {
                match ipc::bind(&ep) {
                    Ok(ipc::Bound::Listening(srv)) => {
                        log("listening for forwarded links");
                        let mut rl = melee_links::RateLimit::default();
                        let e = srv.serve(|line| accept(line, &mut rl));
                        log(&format!("listener stopped: {e}"));
                        return;
                    }
                    Ok(ipc::Bound::Busy) => {
                        if !std::mem::replace(&mut said_busy, true) {
                            log("another copy takes the links; waiting");
                        }
                        std::thread::sleep(std::time::Duration::from_secs(2));
                    }
                    Err(e) => {
                        log(&format!("cannot listen for links: {e}"));
                        return;
                    }
                }
            }
        });
        if let Err(e) = r {
            log(&format!("listener thread: {e}"));
        }
    });
}

/// One forwarded link: rate limit, parse, queue. The reply goes back to the forwarding copy.
pub fn accept(line: &str, rl: &mut melee_links::RateLimit) -> String {
    if !rl.allow(std::time::Instant::now()) {
        log("a forwarded link was dropped: one link per second");
        return "busy: one link per second".into();
    }
    match melee_links::parse(line) {
        Ok(l) => {
            if push(l.to_uri()) {
                log(&format!("forwarded link queued: {}", l.verb()));
                format!("ok {}", l.verb())
            } else {
                "busy: links are queued".into()
            }
        }
        Err(e) => {
            log(&format!("forwarded link refused: {e}"));
            e.to_string()
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// registration

/// Whether this game handles melee:// links (the settings row's state).
pub fn registered() -> bool {
    #[cfg(windows)]
    {
        melee_links::register::is_registered_windows()
    }
    #[cfg(not(windows))]
    {
        match (melee_links::register::data_home(), melee_links::register::config_home()) {
            (Some(d), Some(c)) => melee_links::register::is_registered_linux(&d, &c),
            _ => false,
        }
    }
}

/// Register (`on`) or unregister melee:// for this executable: `--register-links` / `--unregister-links` and the
/// settings row "Open melee links". Returns what was done, line by line.
pub fn set_registered(on: bool) -> Result<Vec<String>, String> {
    #[cfg(windows)]
    {
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            melee_links::register::register_windows(&exe)
        } else {
            melee_links::register::unregister_windows()
        }
    }
    #[cfg(not(windows))]
    {
        let data = melee_links::register::data_home().ok_or("no XDG_DATA_HOME or HOME")?;
        let config = melee_links::register::config_home().ok_or("no XDG_CONFIG_HOME or HOME")?;
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            melee_links::register::register_linux(&exe, &data, &config, true)
        } else {
            melee_links::register::unregister_linux(&data, &config)
        }
    }
}

/// The settings row "Open melee links" turned `on` / off: (un)register, and return the row's state afterwards
/// and its note.
pub fn apply_handler_row(on: bool) -> (bool, String) {
    match set_registered(on) {
        Ok(notes) => {
            for n in &notes {
                log(n);
            }
            log(&format!("settings: melee:// links {}", if on { "registered" } else { "unregistered" }));
            (on, if on { "Melee links open in this game." } else { "Melee links are not handled." }.into())
        }
        Err(e) => {
            log(&format!("settings: melee:// registration failed: {e}"));
            (registered(), format!("failed: {e}"))
        }
    }
}

fn register(on: bool) -> ExitCode {
    let r = set_registered(on);
    match r {
        Ok(notes) => {
            for n in notes {
                println!("links: {n}");
            }
            println!("links: melee:// links {}", if on { "now open in this game" } else { "are no longer handled by this game" });
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("links: {e}");
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// spectate?code=: the Slippi Launcher's Spectate folder (Hero's "Watch live")
//
// Slippi has no public way to turn a connect code into a stream: a viewer sees only the broadcasts sent to their own
// Spectator ID, and the broadcaster has to paste that ID (docs/rust-port/notes/melee-links.md, "spectate?code=").
// So the link does what Slippi supports and Hero's launcher does: the player watches the broadcast in the Slippi
// Launcher's Spectate tab, the Launcher writes it into its Spectate folder as it arrives, and the game plays the new
// file there while it is still being written (slp_play live mode). This code opens no connection of its own.

/// How long a `spectate?code=` link waits for the broadcast's first game file.
pub const SPECTATE_WAIT: std::time::Duration = std::time::Duration::from_secs(300);
/// A game file written this recently when the wait starts is the game going on now (Hero's rule), not an old one.
const LIVE_RECENT: std::time::Duration = std::time::Duration::from_secs(10);
/// The largest Launcher `Settings` file read.
const MAX_SETTINGS_BYTES: u64 = 1 << 20;

/// The folder the Slippi Launcher writes the broadcasts it watches into: `link_spectate_dir` (settings.cfg /
/// `MELEE_LINK_SPECTATE_DIR`), else the Launcher's own `spectateSlpPath` (or `rootSlpPath`/Spectate) setting, else
/// the Launcher's default (`<home>/Slippi/Spectate`; `Documents\Slippi\Spectate` on Windows).
pub fn spectate_dir() -> Option<PathBuf> {
    if let Some(d) = crate::cfg::text("link_spectate_dir") {
        return Some(PathBuf::from(d));
    }
    for f in launcher_settings_files() {
        let Ok(m) = std::fs::metadata(&f) else { continue };
        if m.len() > MAX_SETTINGS_BYTES {
            continue;
        }
        if let Some(d) = std::fs::read_to_string(&f).ok().and_then(|t| spectate_dir_from_settings(&t)) {
            return Some(d);
        }
    }
    default_spectate_dir()
}

/// The Slippi Launcher's `Settings` file (electron-settings, `fileName: "Settings"` in its settings_manager.ts) on
/// this OS. Only the two folder keys are ever taken from it.
fn launcher_settings_files() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            v.push(PathBuf::from(a).join("Slippi Launcher").join("Settings"));
        }
    } else if cfg!(target_os = "macos") {
        if let Some(h) = std::env::var_os("HOME") {
            v.push(PathBuf::from(h).join("Library/Application Support/Slippi Launcher/Settings"));
        }
    } else if let Some(c) = melee_links::register::config_home() {
        v.push(c.join("Slippi Launcher").join("Settings"));
    }
    v
}

/// The spectate folder a Launcher `Settings` file names: `spectateSlpPath`, else `rootSlpPath`/Spectate (both under
/// `settings`, or at the top level in older files). `None` when neither is a nonempty string.
pub fn spectate_dir_from_settings(text: &str) -> Option<PathBuf> {
    let j = melee_net::slippi_mm::Json::parse(text)?;
    let s = j.get("settings").filter(|s| matches!(s, melee_net::slippi_mm::Json::Obj(_))).unwrap_or(&j);
    let key = |k: &str| s.get(k).and_then(|v| v.str()).map(str::trim).filter(|v| !v.is_empty()).map(PathBuf::from);
    key("spectateSlpPath").or_else(|| key("rootSlpPath").map(|r| r.join("Spectate")))
}

/// Where a player's documents go, as the Launcher has it: Windows says where (they may be in OneDrive), elsewhere the home folder.
pub fn documents() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use core::ffi::c_void;
        use std::os::windows::ffi::OsStringExt;
        #[link(name = "shell32")]
        extern "system" {
            fn SHGetFolderPathW(window: *mut c_void, folder: i32, token: *mut c_void, flags: u32, path: *mut u16) -> i32;
        }
        const PERSONAL: i32 = 5;
        let mut path = [0; 260];
        let there = unsafe { SHGetFolderPathW(std::ptr::null_mut(), PERSONAL, std::ptr::null_mut(), 0, path.as_mut_ptr()) } == 0;
        there.then(|| std::ffi::OsString::from_wide(path.split(|c| *c == 0).next().unwrap_or(&[])).into())
    }
    #[cfg(not(windows))]
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// The Launcher's default spectate folder (default_settings.ts: `getDefaultRootSlpPath()`/Spectate).
fn default_spectate_dir() -> Option<PathBuf> {
    Some(documents()?.join("Slippi").join("Spectate"))
}

/// The `.slp` files directly in `dir` with their write times (the Launcher writes one file per game there).
fn live_files(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("slp")))
        .filter_map(|p| std::fs::metadata(&p).and_then(|m| m.modified()).ok().map(|t| (p, t)))
        .collect()
}

/// Wait up to `within` for a game file to appear in `dir`, checking every `poll`; `stop` ends the wait early. Files
/// there at the start are skipped unless written in the last few seconds (a game going on now). Returns the newest.
pub fn wait_for_live(dir: &Path, within: std::time::Duration, poll: std::time::Duration, stop: &std::sync::atomic::AtomicBool) -> Result<PathBuf, String> {
    let now = std::time::SystemTime::now();
    let seen: Vec<PathBuf> = live_files(dir)
        .into_iter()
        .filter(|(_, t)| now.duration_since(*t).is_ok_and(|age| age > LIVE_RECENT))
        .map(|(p, _)| p)
        .collect();
    let t0 = std::time::Instant::now();
    loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Stopped waiting for the broadcast.".into());
        }
        let newest = live_files(dir).into_iter().filter(|(p, _)| !seen.contains(p)).max_by_key(|(_, t)| *t);
        if let Some((p, _)) = newest {
            return Ok(p);
        }
        if t0.elapsed() >= within {
            return Err(format!("No broadcast game appeared in the Slippi Launcher's Spectate folder within {} minutes.", within.as_secs() / 60));
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("melee-links-bin-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A tiny fake replay: the UBJSON start is all the download check reads.
    fn fake_slp(n: usize) -> Vec<u8> {
        let mut v = b"{U\x03raw[$U#l".to_vec();
        v.extend((0..n).map(|i| (i * 7) as u8));
        v
    }

    /// One HTTP response on a loopback port; returns the address and the request the server saw.
    fn serve_once(resp: Vec<u8>) -> (std::net::SocketAddr, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut req = Vec::new();
            let mut b = [0u8; 1024];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut b).unwrap();
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&b[..n]);
            }
            s.write_all(&resp).unwrap();
            String::from_utf8_lossy(&req).into_owned()
        });
        (a, t)
    }

    fn ok_response(body: &[u8]) -> Vec<u8> {
        let mut r = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        r.extend_from_slice(body);
        r
    }

    fn url() -> HttpsUrl {
        HttpsUrl::parse("https://replays.example.com/a/b.slp").unwrap()
    }

    /// The three HTTP caps on the replay download, each against a loopback server that misbehaves (http_mock.rs).
    #[test]
    fn download_http_caps() {
        use crate::http_mock::{serve, Bad};
        use melee_core::inlimits::HTTP_REPLAY_LINK as CAPS;
        use std::time::{Duration, Instant};
        let dir = tmp("dlcaps");
        let conn = |a| {
            let s = std::net::TcpStream::connect(a).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s
        };
        // a declared length over the cap: refused on the header, the held-open body is never waited for
        let (a, _t) = serve(Bad::Declared(CAPS.max_body as u64 + 1));
        let t = Instant::now();
        let e = download_over(conn(a), &url(), None, &dir).unwrap_err();
        assert!(e.contains("larger than") && e.contains("declared"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(2));
        // no length (close-delimited, then chunked), running over: stopped at the cap
        for chunked in [false, true] {
            let (a, t) = serve(Bad::Endless { chunked });
            let e = download_over(conn(a), &url(), None, &dir).unwrap_err();
            assert!(e.contains("larger than"), "{e}");
            assert!(t.join().unwrap() < 4 * CAPS.max_body as u64, "the server was stopped");
        }
        // a slow drip (a byte every 100 ms, every read well within the per-read timeout): the total deadline stops it
        let (a, _t) = serve(Bad::Drip(Duration::from_millis(100)));
        let caps = CAPS.deadline(Duration::from_millis(800));
        let t = Instant::now();
        let e = download_over_caps(conn(a), &url(), None, &dir, &caps, t).unwrap_err();
        assert!(e.contains("too long"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(3));
        assert!(!dir.join("links").exists(), "nothing saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_saves_by_hash_and_aborts_on_mismatch() {
        let dir = tmp("dl");
        let body = fake_slp(5000);
        let h = sha256(&body);
        // a matching hash: saved as links/<sha>.slp, the request is a plain GET of the path with the Host
        let (a, t) = serve_once(ok_response(&body));
        let p = download_over(std::net::TcpStream::connect(a).unwrap(), &url(), Some(h), &dir).unwrap();
        assert_eq!(p, dir.join("links").join(format!("{}.slp", h.hex())));
        assert_eq!(std::fs::read(&p).unwrap(), body);
        let req = t.join().unwrap();
        assert!(req.starts_with("GET /a/b.slp HTTP/1.0\r\nHost: replays.example.com\r\n"), "{req}");
        // no hash in the link: saved under its own hash
        let (a, _t) = serve_once(ok_response(&body));
        assert_eq!(download_over(std::net::TcpStream::connect(a).unwrap(), &url(), None, &dir).unwrap(), p);
        // a mismatch saves nothing
        let other = fake_slp(10);
        let (a, _t) = serve_once(ok_response(&other));
        let e = download_over(std::net::TcpStream::connect(a).unwrap(), &url(), Some(h), &dir).unwrap_err();
        assert!(e.contains("hash mismatch"), "{e}");
        assert!(!dir.join("links").join(format!("{}.slp", sha256(&other).hex())).exists());
        assert_eq!(std::fs::read_dir(dir.join("links")).unwrap().count(), 1, "no partial file left");
        // not a replay, a redirect, a short body
        let (a, _t) = serve_once(ok_response(b"<html>hi</html>"));
        assert!(download_over(std::net::TcpStream::connect(a).unwrap(), &url(), None, &dir).is_err());
        let (a, _t) = serve_once(b"HTTP/1.0 302 Found\r\nLocation: https://evil.example/x\r\n\r\n".to_vec());
        assert!(download_over(std::net::TcpStream::connect(a).unwrap(), &url(), None, &dir).unwrap_err().contains("302"));
        let mut short = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len() + 10).into_bytes();
        short.extend_from_slice(&body);
        let (a, _t) = serve_once(short);
        assert!(download_over(std::net::TcpStream::connect(a).unwrap(), &url(), None, &dir).unwrap_err().contains("cut short"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_replays_by_hash_in_subfolders() {
        let dir = tmp("find");
        std::fs::create_dir_all(dir.join("2026-11")).unwrap();
        let a = fake_slp(100);
        let b = fake_slp(200);
        std::fs::write(dir.join("one.slp"), &a).unwrap();
        std::fs::write(dir.join("2026-11").join("Game_two.SLP"), &b).unwrap();
        std::fs::write(dir.join("notes.txt"), &b).unwrap();
        let ix = dir.join("index").join("replay_index.tsv");
        let found = find_replay_in(&ReplaySel::Sha256(sha256(&b)), &[dir.clone()], &ix).unwrap();
        assert_eq!(found, dir.join("2026-11").join("Game_two.SLP"));
        assert!(find_replay_in(&ReplaySel::Sha256(sha256(b"nothing")), &[dir.clone()], &ix).is_err());
        // the index now holds both replays: the warm search answers from it
        assert_eq!(crate::replay_index::Index::load(&ix).len(), 2);
        assert_eq!(find_replay_in(&ReplaySel::Sha256(sha256(&a)), &[dir.clone()], &ix).unwrap(), dir.join("one.slp"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_args_carry_typed_frames_only() {
        let r = Range { start: Some(600), end: Some(1200) };
        let a = replay_args(vec!["play".into()], Path::new("/r/x.slp"), &r);
        assert_eq!(a, ["play", "--replay", "/r/x.slp", "--replay-seek", "m600", "--replay-end", "1200"]);
        let a = replay_extra(Path::new("x.slp"), &Range::default());
        assert_eq!(a, ["--replay", "x.slp"]);
    }

    #[test]
    fn accept_rate_limits_and_validates() {
        let mut rl = melee_links::RateLimit::default();
        while take().is_some() {}
        assert_eq!(accept("melee://v1/recap/abc", &mut rl), "ok recap");
        assert!(accept("melee://v1/recap/def", &mut rl).starts_with("busy"), "one per second");
        let mut rl = melee_links::RateLimit::default();
        assert!(accept("melee://v1/recap/../x", &mut rl).starts_with("unsupported"));
        assert_eq!(take().as_deref(), Some("melee://v1/recap/abc"));
        assert_eq!(take(), None);
    }

    #[test]
    fn commands() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(is_cmd(&s(&["--link", "x"])));
        assert!(is_cmd(&s(&["replay", "--sha256", "x"])));
        assert!(is_cmd(&s(&["spectate", "--code", "AB-1"])));
        assert!(!is_cmd(&s(&["spectate", "127.0.0.1:7000"])), "the existing spectate command");
        assert!(!is_cmd(&s(&["replays"])));
        assert!(!is_cmd(&s(&["play"])));
    }

    #[test]
    fn spectate_dir_from_launcher_settings() {
        let d = spectate_dir_from_settings(r#"{"settings":{"isoPath":"x","rootSlpPath":"/r","spectateSlpPath":"/s/Spec"}}"#);
        assert_eq!(d, Some(PathBuf::from("/s/Spec")));
        assert_eq!(spectate_dir_from_settings(r#"{"settings":{"rootSlpPath":"/r","spectateSlpPath":""}}"#), Some(PathBuf::from("/r/Spectate")));
        assert_eq!(spectate_dir_from_settings(r#"{"spectateSlpPath":"/flat"}"#), Some(PathBuf::from("/flat")));
        assert_eq!(spectate_dir_from_settings(r#"{"settings":{"isoPath":"x"}}"#), None);
        assert_eq!(spectate_dir_from_settings("not json"), None);
    }

    #[test]
    fn wait_for_live_takes_only_a_new_game_file() {
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;
        let d = tmp("spectate-live");
        let old = d.join("Game_old.slp");
        std::fs::write(&old, fake_slp(4)).unwrap();
        let f = std::fs::File::options().write(true).open(&old).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
        drop(f);
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        let stop = AtomicBool::new(false);
        // only the old game: nothing new within the wait
        let e = wait_for_live(&d, Duration::from_millis(60), Duration::from_millis(10), &stop).unwrap_err();
        assert!(e.contains("No broadcast game"), "{e}");
        // a game file that appears during the wait is taken
        let d2 = d.clone();
        let w = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            std::fs::write(d2.join("Game_live.slp"), fake_slp(0)).unwrap();
        });
        let got = wait_for_live(&d, Duration::from_secs(5), Duration::from_millis(10), &stop).unwrap();
        w.join().unwrap();
        assert_eq!(got.file_name().unwrap(), "Game_live.slp");
        // a game written moments ago when the wait starts is the one going on now
        let got = wait_for_live(&d, Duration::from_secs(1), Duration::from_millis(10), &stop).unwrap();
        assert_eq!(got.file_name().unwrap(), "Game_live.slp");
        // stop ends the wait
        std::fs::remove_file(d.join("Game_live.slp")).unwrap();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(wait_for_live(&d, Duration::from_secs(5), Duration::from_millis(10), &stop).unwrap_err().contains("Stopped"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
