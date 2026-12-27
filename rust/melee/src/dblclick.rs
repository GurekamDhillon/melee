//! A plain double-click of `melee.exe` (no arguments): Slippi online play with friendly defaults.
//!
//! The same as `play --slp auto --slippi-menus on --iso <disc>`, with widescreen, borderless fullscreen, replays in a
//! `Replays` folder and the log in `melee.log`, both next to the exe. Every default applies only where its environment
//! variable is not already set, so launchers and agents that set them keep working unchanged, and those of the game's own
//! settings only where the player saved nothing there ([`settings_env`]). The disc image comes from
//! `iso-path.txt` next to the exe, else a native "open file" dialog (the choice is saved there). Nothing here runs when
//! the command line has any argument. The Slippi login file is only checked for existence, never read.
use crate::setup_window::ROWS;
use std::path::{Path, PathBuf};

pub const ISO_FILE: &str = "iso-path.txt";
pub const LOG_FILE: &str = "melee.log";
pub const SETTINGS_FILE: &str = "settings.txt";
pub const PICK_TITLE: &str = "Pick your Melee NTSC 1.02 disc image";
/// Logged when the game starts without a Slippi login (offline play, retail menus).
pub const NO_LOGIN_OFFLINE: &str = "no Slippi login found: starting offline with the normal menus. Sign in once in the Slippi Launcher to play online.";

/// Whether the Slippi login file is there (its contents are never read here).
pub fn has_login(login: Option<&Path>) -> bool {
    login.is_some_and(Path::is_file)
}

/// The `play` command line of a double-click: the Slippi online menus only with a login.
pub fn play_args(online: bool, slp: &[&str], iso: String) -> Vec<String> {
    let menus: &[&str] = if online { &["--slippi-menus", "on"] } else { &[] };
    ["play"].iter().chain(slp).chain(menus).chain(&["--iso"]).map(|s| s.to_string()).chain([iso]).collect()
}
const CAPTION: &str = "Melee (Rust engine)";
/// A log bigger than this is moved aside to `melee.old.log` at the start of a double-click session.
const LOG_ROLL_BYTES: u64 = 20 * 1024 * 1024;

/// settings.txt's pairs for the environment, then a first start's (the first of a name counts). The rows the game's own
/// settings have are only defaults: what the player saved there wins (melee_data settings.rs).
pub fn settings_env(text: &str) -> Vec<(String, String)> {
    let row = |k: &str| ROWS.contains(&k);
    let first = crate::setup_window::Settings::default().to_env().into_iter().filter(|(k, _)| row(k)).filter_map(|(k, v)| Some((k.into(), v?)));
    // without an older setup window's MELEE_WIDESCREEN: settings.cfg's Aspect ratio holds it now (setup_window.rs KEYS)
    let all = parse_settings(text).into_iter().chain(first).filter(|(k, _)| k != "MELEE_WIDESCREEN");
    all.map(|(k, v)| (if row(&k) { k.replacen("MELEE_", "MELEE_DEFAULT_", 1) } else { k }, v)).collect()
}

/// The environment defaults of a double-click, as (name, value) pairs; the caller applies only the unset ones.
pub fn env_defaults(exe_dir: &Path, login: Option<&Path>) -> Vec<(&'static str, String)> {
    let mut v = vec![
        ("MELEE_SLP_DIR", exe_dir.join("Replays").display().to_string()),
        ("MELEE_LOG_FILE", exe_dir.join(LOG_FILE).display().to_string()),
        // the netplay port: never the Slippi spectator feed's 51441 (live_out::NETPLAY_PORT_DEFAULT)
        ("YOUGAME_SLIPPI_UDP_PORT", crate::live_out::NETPLAY_PORT_DEFAULT.to_string()),
        // `--slippi-menus on` is also read from the process's own command line, which is empty here
        ("MELEE_SLIPPI_MENUS", "on".to_string()),
    ];
    if let Some(l) = login {
        v.push(("YOUGAME_SLIPPI_USER_JSON", l.display().to_string()));
    }
    v
}

/// Set each default whose variable `is_set` says is missing; returns the names that were set.
pub fn apply_defaults(defaults: &[(&'static str, String)], is_set: &dyn Fn(&str) -> bool, set: &mut dyn FnMut(&str, &str)) -> Vec<&'static str> {
    let mut done = Vec::new();
    for (k, v) in defaults {
        if !is_set(k) {
            set(k, v);
            done.push(*k);
        }
    }
    done
}

/// The disc path in an `iso-path.txt`: first non-empty line, BOM, quotes and line ends removed (spaces and Unicode kept).
pub fn parse_iso_path(text: &str) -> Option<PathBuf> {
    let t = text.trim_start_matches('\u{feff}');
    t.lines().map(|l| l.trim().trim_matches('"').trim()).find(|l| !l.is_empty()).map(PathBuf::from)
}

/// `settings.txt` next to the exe: `KEY=VALUE` lines (blank lines and `#` / `;` comments allowed). Only `MELEE_*` keys
/// are taken; anything else is ignored. The last line for a key wins.
pub fn parse_settings(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim().trim_matches('"').trim());
        let ok_key = k.starts_with("MELEE_") && k.len() > 6 && k.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
        if ok_key && !v.is_empty() {
            out.retain(|(n, _)| n != k);
            out.push((k.to_string(), v.to_string()));
        }
    }
    out
}

pub fn read_iso_path(file: &Path) -> Option<PathBuf> {
    parse_iso_path(&std::fs::read_to_string(file).ok()?)
}

pub fn write_iso_path(file: &Path, iso: &Path) -> std::io::Result<()> {
    std::fs::write(file, format!("{}\n", iso.display()))
}

/// What the double-click does after its setup: the `play` arguments, or the exit code to stop with.
pub enum Outcome {
    Play(Vec<String>),
    Stop(u8),
}

fn dialogs_off() -> bool {
    std::env::var_os("MELEE_NO_DIALOG").is_some() || std::env::var_os("MELEE_PAD_SCRIPT").is_some()
}

/// A message box (a console line too). Skipped with MELEE_NO_DIALOG / MELEE_PAD_SCRIPT, like `disc::tell_player`.
pub fn say(msg: &str) {
    eprintln!("melee: {msg}");
    #[cfg(windows)]
    if !dialogs_off() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK, MB_TOPMOST};
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (t, c) = (w(msg), w(CAPTION));
        unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), MB_OK | MB_ICONINFORMATION | MB_TOPMOST) };
    }
}

/// The native "open file" dialog for the disc image. None when cancelled (or off Windows / dialogs disabled).
#[cfg(windows)]
pub(crate) fn pick_disc() -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    if dialogs_off() {
        return None;
    }
    let title: Vec<u16> = PICK_TITLE.encode_utf16().chain([0]).collect();
    let filter: Vec<u16> = "Disc images (*.iso;*.gcm)\0*.iso;*.gcm\0All files (*.*)\0*.*\0\0".encode_utf16().collect();
    let mut buf = vec![0u16; 32768];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}
#[cfg(not(windows))]
pub(crate) fn pick_disc() -> Option<PathBuf> {
    None
}

/// Free the console when this process alone owns it (a double-click made it; a command prompt shares its own), so no
/// black window stays open. The log file has the output.
#[cfg(windows)]
fn detach_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut ids = [0u32; 4];
    let n = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), ids.len() as u32) };
    if n == 1 {
        unsafe { FreeConsole() };
    }
}
#[cfg(not(windows))]
fn detach_own_console() {}

/// Everything a double-click needs before the game starts. Call only when the command line is empty.
pub fn prepare() -> Outcome {
    let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."));
    let exe = exe.join(std::env::var_os("MELEE_SETUP_DIR").unwrap_or_default()); // tests
    let _ = std::env::set_current_dir(&exe); // saves and settings land beside the exe, wherever it was started from
    // roll a huge log before the redirect opens it
    let log = exe.join(LOG_FILE);
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > LOG_ROLL_BYTES) {
        let _ = std::fs::rename(&log, exe.join("melee.old.log"));
    }
    // settings.txt first (it never overrides the real environment)
    for (k, v) in settings_env(&std::fs::read_to_string(exe.join(SETTINGS_FILE)).unwrap_or_default()) {
        if std::env::var_os(&k).is_none() {
            std::env::set_var(k, v);
        }
    }
    // then where the player's settings.cfg is: the setup window reads and writes it
    crate::data_home::apply(&["play".to_string()]);
    // the setup window (setup_window.rs): shows the choices, keeps them there and in settings.txt / iso-path.txt
    if let Some(stop) = crate::setup_window::choose(&exe) {
        return stop;
    }
    // the Slippi Launcher's login where the Launcher keeps it on this OS (data_home.rs): after settings.txt, so an agent
    // marker there counts; never in a portable install (agy rv53 #6) or an agent run. An empty override is no override.
    if std::env::var_os("YOUGAME_SLIPPI_USER_JSON").is_some_and(|v| v.is_empty()) {
        std::env::remove_var("YOUGAME_SLIPPI_USER_JSON");
    }
    let login = crate::data_home::player_login(&[]);
    let defaults = env_defaults(&exe, login.as_deref());
    apply_defaults(&defaults, &|k| std::env::var_os(k).is_some(), &mut |k, v| std::env::set_var(k, v));
    // the renderer's low-spec defaults (integrated GPUs) apply on this path only, and never to what the player chose
    std::env::set_var("MELEE_DBLCLICK", "1");
    if crate::cfg::text("anisotropy").is_some() {
        std::env::set_var("MELEE_ANISO_EXPLICIT", "1");
    }
    detach_own_console();
    let log_at = std::env::var("MELEE_LOG_FILE").unwrap_or_else(|_| log.display().to_string());

    // Slippi login: only its existence is checked here. Without one the game still starts, offline, with the
    // retail menus (owner, Nov 28: "Play start the game for offline play"); the Slippi online menus need the login,
    // and the setup window's Slippi line says how to get one.
    let login = std::env::var_os("YOUGAME_SLIPPI_USER_JSON").map(PathBuf::from);
    let online = has_login(login.as_deref());
    if !online {
        eprintln!("melee: {NO_LOGIN_OFFLINE}");
        std::env::remove_var("YOUGAME_SLIPPI_USER_JSON");
        std::env::set_var("MELEE_SLIPPI_MENUS", "off");
    }

    // disc image
    let iso_file = exe.join(ISO_FILE);
    let iso = match read_iso_path(&iso_file).filter(|p| p.is_file()) {
        Some(p) => p,
        None => match pick_disc() {
            Some(p) => {
                if let Err(e) = write_iso_path(&iso_file, &p) {
                    eprintln!("melee: could not save {ISO_FILE}: {e}");
                }
                p
            }
            None => {
                say("No disc image chosen. Start Melee again and pick your Melee NTSC 1.02 disc image (.iso or .gcm).");
                return Outcome::Stop(0);
            }
        },
    };
    let iso_s = iso.display().to_string();
    let bad = crate::disc::identify(&iso_s).err().or_else(|| crate::disc::Disc::open(&iso_s).err());
    if let Some(e) = bad {
        let one = e.lines().next().unwrap_or("").trim_end_matches('.').to_string();
        say(&format!("This disc image can't be played: {one}. Delete {ISO_FILE} next to melee.exe to pick another one. Log: {log_at}"));
        return Outcome::Stop(4);
    }
    // replays: `--slp auto` unless the setup window's MELEE_SLP_RECORD says otherwise (play reads it then)
    let slp: &[&str] = if std::env::var_os("MELEE_SLP_RECORD").is_some() { &[] } else { &["--slp", "auto"] };
    Outcome::Play(play_args(online, slp, iso_s))
}

/// After the game: a failure exit gets one plain message saying where the log is.
pub fn after(code: &std::process::ExitCode) {
    if *code != std::process::ExitCode::SUCCESS {
        say(&format!("Melee stopped because of an error. Details are in the log: {}", std::env::var("MELEE_LOG_FILE").unwrap_or_else(|_| LOG_FILE.into())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dblclick-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn iso_path_roundtrips_with_spaces_and_unicode() {
        let d = tmp("iso");
        let f = d.join(ISO_FILE);
        let iso = PathBuf::from("C:\\Spiele und Filme\\Mel\u{e9}e \u{65e5}\u{672c}\u{8a9e}\\SSBM (NTSC) v1.02.iso");
        write_iso_path(&f, &iso).unwrap();
        assert_eq!(read_iso_path(&f), Some(iso));
        assert_eq!(read_iso_path(&d.join("missing.txt")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn parses_bom_crlf_quotes_and_blank_lines() {
        assert_eq!(parse_iso_path("\u{feff}\r\n\"D:\\my games\\m.iso\"\r\nsecond"), Some(PathBuf::from("D:\\my games\\m.iso")));
        assert_eq!(parse_iso_path("  \n \r\n"), None);
        assert_eq!(parse_iso_path(""), None);
    }

    #[test]
    fn settings_parser_takes_melee_keys_only() {
        let t = "\u{feff}# slow PC\r\nMELEE_RENDER_SCALE=1\r\n  MELEE_MSAA = 0 \n;x\nPATH=evil\nmelee_lower=1\nMELEE_FULLSCREEN=\"off\"\nMELEE_EMPTY=\nnoequals\nMELEE_RENDER_SCALE=2\nMELEE_=1\n";
        let v = parse_settings(t);
        let get = |k: &str| v.iter().find(|(n, _)| n == k).map(|(_, x)| x.as_str());
        assert_eq!(get("MELEE_RENDER_SCALE"), Some("2"));
        assert_eq!(get("MELEE_MSAA"), Some("0"));
        assert_eq!(get("MELEE_FULLSCREEN"), Some("off"));
        assert_eq!(v.len(), 3, "{v:?}");
        assert!(parse_settings("").is_empty());
    }

    #[test]
    fn defaults_never_override_set_variables() {
        let d = env_defaults(Path::new("C:\\Friend Folder"), Some(Path::new("C:\\Users\\x\\AppData\\Roaming\\Slippi Launcher\\netplay\\User\\Slippi\\user.json")));
        let names: Vec<_> = d.iter().map(|(k, _)| *k).collect();
        for k in ["MELEE_SLP_DIR", "MELEE_LOG_FILE", "YOUGAME_SLIPPI_USER_JSON", "YOUGAME_SLIPPI_UDP_PORT", "MELEE_SLIPPI_MENUS"] {
            assert!(names.contains(&k), "{k}");
        }
        let get = |k: &str| d.iter().find(|(n, _)| *n == k).unwrap().1.clone();
        assert!(get("MELEE_LOG_FILE").ends_with("melee.log") && get("MELEE_LOG_FILE").contains("Friend Folder"));
        assert!(get("MELEE_SLP_DIR").ends_with("Replays"));
        assert!(get("YOUGAME_SLIPPI_USER_JSON").ends_with("user.json") && get("YOUGAME_SLIPPI_USER_JSON").contains("Slippi Launcher"));
        // MELEE_SLP_DIR and the log are already set: only the rest are applied
        let mut applied = Vec::new();
        let done = apply_defaults(&d, &|k| k == "MELEE_SLP_DIR" || k == "MELEE_LOG_FILE", &mut |k, v| applied.push((k.to_string(), v.to_string())));
        assert_eq!(done.len(), d.len() - 2);
        assert!(!applied.iter().any(|(k, _)| k == "MELEE_SLP_DIR" || k == "MELEE_LOG_FILE"));
        // nothing set: everything is applied; no login found: no login default
        assert_eq!(apply_defaults(&d, &|_| false, &mut |_, _| {}).len(), d.len());
        assert!(!env_defaults(Path::new("x"), None).iter().any(|(k, _)| *k == "YOUGAME_SLIPPI_USER_JSON"));
    }

    /// Borderless at a first start; what the player saved in the game holds, over settings.txt too; a flag wins.
    #[test]
    fn a_double_click_keeps_what_the_game_saved() {
        use melee_platform::FullscreenMode::*;
        let mode = |txt: &str, saved: Option<&str>, args: &[&str]| {
            let pairs = settings_env(txt);
            let env = |k: &str| pairs.iter().find(|p| p.0 == format!("MELEE_{}", k.to_ascii_uppercase())).map(|p| p.1.clone());
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            let mut file = |k: &str| saved.filter(|_| k == "fullscreen").map(str::to_string);
            crate::display::Display::resolve_env(&args, &mut file, &env).unwrap().fullscreen
        };
        assert_eq!(mode("", None, &[]), Borderless);
        assert_eq!(mode("", Some("off"), &[]), Off);
        assert_eq!(mode("", Some("off"), &["--fullscreen"]), Borderless);
        assert_eq!(mode("MELEE_FULLSCREEN=exclusive\n", None, &[]), Exclusive);
        assert_eq!(mode("MELEE_FULLSCREEN=exclusive\n", Some("off"), &[]), Off);
        // the other lines are the player's own variables
        let env = settings_env("MELEE_WIDESCREEN=0\nMELEE_VRR=off\n");
        let want = [("MELEE_VRR", "off"), ("MELEE_DEFAULT_FULLSCREEN", "borderless"), ("MELEE_DEFAULT_VOLUME", "30")];
        assert_eq!(env, want.map(|(k, v)| (k.to_string(), v.to_string())));
    }

    /// settings.txt, then the player's settings.cfg, then the setup window (skipped) on both, in processes of their own:
    /// a start sets its environment.
    #[test]
    fn a_start_reads_its_files_in_order() {
        const CHILD: &str = "DBLCLICK_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            prepare();
            return;
        }
        let d = tmp("start");
        let home = d.join(if cfg!(target_os = "macos") { "Library/Application Support/melee-rs" } else { "melee-rs" });
        std::fs::create_dir_all(&home).unwrap();
        // a disc by its header only
        let mut disc = b"GALE01\0\x02".to_vec();
        disc.resize(0x0020_0000, 0);
        disc[0x1C..0x20].copy_from_slice(&[0xC2, 0x33, 0x9F, 0x3D]);
        std::fs::write(d.join("fake.iso"), disc).unwrap();
        write_iso_path(&d.join(ISO_FILE), &d.join("fake.iso")).unwrap();
        let (txt, cfg) = (d.join(SETTINGS_FILE), home.join("settings.cfg"));
        let start = |typed: &[(&str, &str)], shows: &str| {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap());
            for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("MELEE_")) {
                c.env_remove(k);
            }
            for k in ["APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "HOME"] {
                c.env(k, &d);
            }
            // AUTOPLAY: a window that should not be there closes itself
            c.env(CHILD, "1").env("MELEE_SETUP_DIR", &d).env("MELEE_AUDIO_CFG", d.join("audio.cfg")).env("MELEE_NO_DIALOG", "1").env("MELEE_SETUP_AUTOPLAY", "1");
            let out = c.envs(typed.iter().copied()).args(["--exact", "dblclick::tests::a_start_reads_its_files_in_order", "--nocapture"]).output().unwrap();
            let log = String::from_utf8_lossy(&out.stderr);
            assert!(log.contains(&format!("setup: play: display {shows}")), "{log}");
        };
        // an older window's Low, and 4x MSAA picked in the game since: both are kept, and nothing typed is saved
        let low = "MELEE_RENDER_SCALE=1\nMELEE_MSAA=1\nMELEE_VOLUME=55\n";
        std::fs::write(&txt, format!("{low}MELEE_SETUP_SKIP=1\n")).unwrap();
        std::fs::write(&cfg, "fullscreen=off\nmsaa=4\n").unwrap();
        for _ in 0..2 {
            start(&[("MELEE_WIDESCREEN", "0")], "Window widescreen false quality Custom volume 55");
        }
        assert!(std::fs::read_to_string(&txt).unwrap().starts_with(low));
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "fullscreen=off\nmsaa=4\n");
        // an older window's 4:3 moves to settings.cfg; a settings.cfg that settings.txt names is the player's
        std::fs::write(&txt, "MELEE_SETUP_SKIP=1\nMELEE_WIDESCREEN=0\nMELEE_SETTINGS_CFG=other.cfg\n").unwrap();
        start(&[], "Borderless widescreen false quality Auto volume 30");
        assert!(std::fs::read_to_string(d.join("other.cfg")).unwrap().contains("widescreen=0"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_login_plays_offline_with_the_normal_menus() {
        assert!(!has_login(None));
        assert!(!has_login(Some(Path::new("definitely/not/here/user.json"))));
        let off = play_args(false, &["--slp", "auto"], "d.iso".into());
        assert_eq!(off, ["play", "--slp", "auto", "--iso", "d.iso"]);
        let on = play_args(true, &[], "d.iso".into());
        assert_eq!(on, ["play", "--slippi-menus", "on", "--iso", "d.iso"]);
    }
}
