//! The setup window: what `melee` shows when it starts with no arguments (a double-click), before the game window
//! opens. dblclick.rs calls [`choose`] once settings.txt and the player's settings.cfg are in place; its other steps
//! (the Slippi login, the defaults, iso-path.txt, the disc check) then run on what the window saved.
//!
//! One small native window (egui on the engine's own winit + wgpu): the disc image (a path field, Browse with the
//! system file dialog, and the engine's own header check, `disc::identify`, as a status line), display mode, aspect,
//! quality, volume, replays, the FPS counter, the Slippi sign-in state, and PLAY. Everything is remembered between
//! runs (the game's own rows in its settings.cfg, the rest in settings.txt and iso-path.txt beside the exe), so the
//! second start is one click or Enter.
//! With "Skip this window next time" the game starts straight away; holding Shift at start (Windows) or
//! `MELEE_SETUP=1` brings the window back. `MELEE_SETUP=0` never shows it (the double-click then runs as dblclick.rs
//! alone does).
//!
//! The window chooses `MELEE_*` values ([`Settings::to_env`]); the game reads them as it always has (slp_export, the
//! platform loop). The rows its own settings have too ([`ROWS`]) open with what the game would use, and the ones the
//! player changes are saved there: whoever chose last wins. Nothing here reaches the simulation.
//!
//! The window draws on events only (winit `ControlFlow::Wait`, a redraw when egui asks for one): an idle window costs
//! no CPU or GPU. The Slippi line checks only that the Slippi Launcher's login file exists; the file is never opened.
//!
//! Test hooks (no OS input is ever needed):
//! * `MELEE_SETUP_AUTOPLAY=N`: press PLAY after N frames (if the disc is valid; else close after N frames).
//! * `MELEE_SETUP_SHOT=<png>` (+ `MELEE_SETUP_SHOT_SCALE=1.5`): no window at all; the window's contents are drawn
//!   into an offscreen texture at that scale factor and saved, then the process ends. `MELEE_SETUP_REDACT=1` shows
//!   the disc field as a placeholder path in the picture.
//! * `MELEE_SETUP_DIR=<dir>`: the double-click's folder: settings.txt, iso-path.txt, the log (default: the exe's).
//! * `MELEE_SETUP_SLIPPI_LOGIN=<file>`: the login file to look for instead of the Slippi Launcher's.
use std::path::{Path, PathBuf};
use std::sync::Arc;

// ---------------------------------------------------------------------------------------------------------------
// The choices and their MELEE_* mapping
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayMode {
    /// Exclusive fullscreen (`MELEE_FULLSCREEN=exclusive`).
    Fullscreen,
    /// Borderless fullscreen (`MELEE_FULLSCREEN=borderless`).
    Borderless,
    /// A window (`MELEE_FULLSCREEN=off`).
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// The engine's own defaults for the adapter (no MELEE_RENDER_SCALE / MELEE_MSAA set).
    Auto,
    Low,
    Medium,
    High,
    /// A scale and MSAA of no preset, picked in the game: no button is lit.
    Custom,
}

impl Quality {
    pub const ALL: [Quality; 4] = [Quality::Auto, Quality::Low, Quality::Medium, Quality::High];

    /// (render scale in 480-line steps, MSAA samples); None: Auto, the engine decides (display.rs defaults).
    pub fn preset(self) -> Option<(u32, u32)> {
        match self {
            Quality::Auto | Quality::Custom => None,
            Quality::Low => Some((1, 1)),
            Quality::Medium => Some((2, 2)),
            Quality::High => Some((3, 4)),
        }
    }

    /// The preset a render scale / MSAA pair is (unset: automatic, and off).
    pub fn from_knobs(scale: Option<u32>, msaa: Option<u32>) -> Quality {
        let pair = |q: &Quality| q.preset().map_or((None, 1), |(s, m)| (Some(s), m));
        Quality::ALL.into_iter().find(|q| pair(q) == (scale, msaa.unwrap_or(1))).unwrap_or(Quality::Custom)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The disc image path (`GW_ISO_VANILLA`); empty: none chosen yet.
    pub iso: String,
    pub display: DisplayMode,
    pub widescreen: bool,
    pub quality: Quality,
    /// 0..=100 (`MELEE_VOLUME`).
    pub volume: u8,
    /// Every match as a Slippi replay (`MELEE_SLP_RECORD=auto`, into `MELEE_SLP_DIR` / Replays).
    pub save_replays: bool,
    /// `MELEE_SHOW_FPS`.
    pub show_fps: bool,
    /// Start the game without this window next time (`MELEE_SETUP_SKIP`).
    pub skip_window: bool,
}

impl Default for Settings {
    fn default() -> Self {
        // port/dblclick's no-argument defaults: borderless fullscreen, widescreen, every match saved; the engine's own
        // volume, 100, is far too loud for a first launch (the owner's ears, Nov 28)
        Settings { iso: String::new(), display: DisplayMode::Borderless, widescreen: true, quality: Quality::Auto, volume: 30, save_replays: true, show_fps: false, skip_window: false }
    }
}

/// This window's lines in settings.txt. `MELEE_WIDESCREEN` is only read (an older settings.txt's, or the real
/// environment's) and stripped on save: the window's Widescreen / 4:3 is kept in settings.cfg with the Aspect ratio
/// row (display.rs `save_widescreen_choice`), so an in-game pick is not overridden at every start.
const KEYS: [&str; 4] = ["MELEE_WIDESCREEN", "MELEE_SLP_RECORD", "MELEE_SHOW_FPS", "MELEE_SETUP_SKIP"];

/// The choices that are rows of the game's own settings. Their lines in settings.txt (an older window wrote some) are
/// only defaults (dblclick.rs `settings_env`), and stay as they are.
pub const ROWS: [&str; 4] = ["MELEE_FULLSCREEN", "MELEE_RENDER_SCALE", "MELEE_MSAA", "MELEE_VOLUME"];

fn truthy(v: &str) -> bool {
    !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no")
}

impl Settings {
    /// The environment the game reads for these choices: `Some(v)` sets the key, `None` removes it (the engine's
    /// default applies).
    pub fn to_env(&self) -> Vec<(&'static str, Option<String>)> {
        let fs = match self.display {
            DisplayMode::Fullscreen => "exclusive",
            DisplayMode::Borderless => "borderless",
            DisplayMode::Window => "off",
        };
        let (scale, msaa) = match self.quality.preset() {
            Some((s, m)) => (Some(s.to_string()), Some(m.to_string())),
            None => (None, None),
        };
        vec![
            ("GW_ISO_VANILLA", (!self.iso.trim().is_empty()).then(|| self.iso.trim().to_string())),
            ("MELEE_FULLSCREEN", Some(fs.into())),
            ("MELEE_RENDER_SCALE", scale),
            ("MELEE_MSAA", msaa),
            ("MELEE_VOLUME", Some(self.volume.min(100).to_string())),
            // dblclick.rs adds `--slp auto` only while MELEE_SLP_RECORD is unset; "off" stops it (play.rs reads it)
            ("MELEE_SLP_RECORD", Some(if self.save_replays { "auto" } else { "off" }.into())),
            // the platform loop and the presenter treat any MELEE_SHOW_FPS as on: off is no key at all
            ("MELEE_SHOW_FPS", self.show_fps.then(|| "1".into())),
            ("MELEE_SETUP_SKIP", Some(if self.skip_window { "1" } else { "0" }.into())),
        ]
    }

    /// `base` with every key `lookup` knows read over it (the inverse of [`Settings::to_env`]). A value that does
    /// not parse keeps `base`'s choice.
    pub fn from_env(base: &Settings, lookup: &mut dyn FnMut(&str) -> Option<String>) -> Settings {
        let mut s = base.clone();
        if let Some(v) = lookup("GW_ISO_VANILLA") {
            s.iso = v.trim().to_string();
        }
        if let Some(v) = lookup("MELEE_FULLSCREEN") {
            match v.trim().to_ascii_lowercase().as_str() {
                "exclusive" | "fullscreen" => s.display = DisplayMode::Fullscreen,
                "borderless" | "on" | "1" => s.display = DisplayMode::Borderless,
                "off" | "0" | "windowed" | "window" => s.display = DisplayMode::Window,
                _ => {}
            }
        }
        if let Some(v) = lookup("MELEE_WIDESCREEN") {
            s.widescreen = truthy(&v);
        }
        // a record this window wrote leaves out the keys that are off / Auto: there, a missing key means that
        let whole = lookup("MELEE_SETUP_SKIP").is_some();
        let (scale, msaa) = (lookup("MELEE_RENDER_SCALE"), lookup("MELEE_MSAA"));
        if whole || scale.is_some() || msaa.is_some() {
            let num = |v: Option<String>| v.and_then(|v| v.trim().parse::<u32>().ok()).filter(|&n| n > 0);
            s.quality = Quality::from_knobs(num(scale), num(msaa));
        }
        if let Some(v) = lookup("MELEE_VOLUME").and_then(|v| v.trim().parse::<i32>().ok()) {
            s.volume = v.clamp(0, 100) as u8;
        }
        match lookup("MELEE_SLP_RECORD") {
            Some(v) => s.save_replays = truthy(&v),
            None if whole => s.save_replays = false,
            None => {}
        }
        match lookup("MELEE_SHOW_FPS") {
            Some(v) => s.show_fps = truthy(&v),
            None if whole => s.show_fps = false,
            None => {}
        }
        if let Some(v) = lookup("MELEE_SETUP_SKIP") {
            s.skip_window = truthy(&v);
        }
        s
    }

    /// The rows that differ from `was`, as the game saves them. One left alone is not among them: what the game saved
    /// holds. A picked quality is both of its rows, so Auto also clears a scale and MSAA of no preset.
    fn changed(&self, was: &Settings) -> Vec<(&'static str, String)> {
        let old = was.to_env();
        let picked = self.quality != was.quality;
        let new = self.to_env().into_iter().filter(|row| ROWS.contains(&row.0) && (!old.contains(row) || picked && row.1.is_none()));
        new.map(|(k, v)| (k, v.unwrap_or_else(|| if k == "MELEE_MSAA" { "1" } else { "auto" }.into()))).collect()
    }

    /// Hand the choices to the game: the rows changed since `was` into its own files, over what the environment said (the
    /// window is the player's answer), the rest as its environment.
    pub fn apply(&self, was: &Settings) {
        for (k, v) in self.changed(was) {
            match k {
                "MELEE_VOLUME" => _ = melee_audio::output::save_volume(self.volume as i32),
                _ => crate::cfg::open().set_str(&k.trim_start_matches("MELEE_").to_ascii_lowercase(), &v),
            }
            std::env::remove_var(k);
        }
        for (k, v) in self.to_env().into_iter().filter(|(k, _)| !ROWS.contains(k)) {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Storage: port/dblclick's files beside the exe. settings.txt holds the MELEE_* choices (other keys in it are kept),
// iso-path.txt the disc path.
// ---------------------------------------------------------------------------------------------------------------

/// The remembered choices: settings.txt's MELEE_* pairs, and GW_ISO_VANILLA from iso-path.txt.
pub fn store_load(dir: &Path) -> Vec<(String, String)> {
    let mut v = crate::dblclick::parse_settings(&std::fs::read_to_string(dir.join(crate::dblclick::SETTINGS_FILE)).unwrap_or_default());
    if let Some(iso) = crate::dblclick::read_iso_path(&dir.join(crate::dblclick::ISO_FILE)) {
        v.push(("GW_ISO_VANILLA".into(), iso.display().to_string()));
    }
    v
}

/// settings.txt with this window's lines replaced (a key with no value is removed); every other line kept.
pub fn merge_settings(old: &str, s: &Settings) -> String {
    let ours = |k: &str| KEYS.contains(&k);
    let mut out: String = old
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|l| l.split_once('=').map_or(true, |(k, _)| !ours(k.trim())))
        .map(|l| format!("{l}\n"))
        .collect();
    if out.is_empty() {
        out.push_str("# GD's Melee: the setup window's choices (MELEE_* values the game reads); other MELEE_* lines are kept\n");
    }
    for (k, v) in s.to_env() {
        if let (true, Some(v)) = (ours(k), v) {
            out.push_str(&format!("{k}={v}\n"));
        }
    }
    out
}

/// Remember `s`: settings.txt and iso-path.txt.
pub fn store_save(dir: &Path, s: &Settings) -> Result<(), String> {
    let p = dir.join(crate::dblclick::SETTINGS_FILE);
    let text = merge_settings(&std::fs::read_to_string(&p).unwrap_or_default(), s);
    std::fs::write(&p, text).map_err(|e| format!("could not save {} ({})", crate::dblclick::SETTINGS_FILE, e.kind()))?;
    if !s.iso.trim().is_empty() {
        crate::dblclick::write_iso_path(&dir.join(crate::dblclick::ISO_FILE), Path::new(s.iso.trim())).map_err(|e| format!("could not save {} ({})", crate::dblclick::ISO_FILE, e.kind()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Startup: the one call dblclick.rs makes on a no-argument start
// ---------------------------------------------------------------------------------------------------------------

/// What the window opens with: the game's own rows as it would use them now, the rest from the process environment over
/// the remembered choices; widescreen from the Aspect ratio setting (settings.cfg, display.rs), unless an older
/// settings.txt still holds it.
pub fn defaults(stored: &[(String, String)]) -> Settings {
    let base = Settings { widescreen: crate::display::aspect_setting().wide(), ..Settings::default() };
    let mut lookup = |k: &str| match k {
        "MELEE_VOLUME" => Some(melee_audio::output::load_volume().to_string()),
        _ if ROWS.contains(&k) => crate::cfg::text(&k.trim_start_matches("MELEE_").to_ascii_lowercase()),
        _ => std::env::var(k).ok().filter(|v| !v.is_empty()).or_else(|| stored.iter().rev().find(|(sk, _)| sk == k).map(|(_, v)| v.clone())),
    };
    Settings::from_env(&base, &mut lookup)
}

/// The no-argument start (dblclick.rs, before it reads iso-path.txt; `dir`: its folder): show the window, then save the
/// choices and hand them to the game. None: carry on (the choices are saved, or the window is off or skipped); Some: stop
/// with that outcome (the window was closed, or a test shot was taken).
pub fn choose(dir: &Path) -> Option<crate::dblclick::Outcome> {
    use crate::dblclick::Outcome;
    let force = match std::env::var("MELEE_SETUP").ok().as_deref().map(str::trim) {
        Some("0") | Some("off") => return None,
        Some("1") | Some("on") => true,
        _ => shift_held(),
    };
    let stored = store_load(dir);
    let was = defaults(&stored);
    if let Some(shot) = std::env::var_os("MELEE_SETUP_SHOT").filter(|s| !s.is_empty()) {
        let scale = std::env::var("MELEE_SETUP_SHOT_SCALE").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0);
        return Some(match screenshot(was, Path::new(&shot), scale) {
            Ok((w, h)) => {
                eprintln!("setup: shot {} ({w}x{h}, scale {scale})", Path::new(&shot).display());
                Outcome::Stop(0)
            }
            Err(e) => {
                eprintln!("setup: shot: {e}");
                Outcome::Stop(1)
            }
        });
    }
    let chosen = if was.skip_window && !force && disc_status(&was.iso).is_ok() {
        eprintln!("setup: window skipped (\"Skip this window next time\")");
        was.clone()
    } else {
        match run(was.clone()) {
            Some(s) => s,
            None => {
                eprintln!("setup: closed");
                return Some(Outcome::Stop(0));
            }
        }
    };
    if let Err(e) = store_save(dir, &chosen) {
        eprintln!("setup: {e}");
    }
    if chosen.widescreen != was.widescreen {
        // the player's answer, over one typed for this start
        ["MELEE_ASPECT", "MELEE_WIDESCREEN"].map(|k| std::env::remove_var(k));
        crate::display::save_widescreen_choice(chosen.widescreen);
    } else if let Some((_, old)) = stored.iter().find(|(k, _)| k == "MELEE_WIDESCREEN") {
        // an older settings.txt's, whose line is gone now
        crate::display::save_widescreen_choice(truthy(old));
    }
    chosen.apply(&was);
    eprintln!(
        "setup: play: display {:?} widescreen {} quality {:?} volume {} replays {} show_fps {}",
        chosen.display, chosen.widescreen, chosen.quality, chosen.volume, chosen.save_replays, chosen.show_fps
    );
    None
}

/// Shift held as the game starts (Windows; elsewhere `MELEE_SETUP=1`).
#[cfg(windows)]
fn shift_held() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(vk: i32) -> i16;
    }
    const VK_SHIFT: i32 = 0x10;
    unsafe { (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
fn shift_held() -> bool {
    false
}

// ---------------------------------------------------------------------------------------------------------------
// Disc, Slippi and logs
// ---------------------------------------------------------------------------------------------------------------

/// The disc line: Ok, or a plain reason (the engine's own check, `disc::identify`; never the path).
pub fn disc_status(path: &str) -> Result<(), String> {
    let p = path.trim();
    if p.is_empty() {
        return Err("Choose your disc image to play.".into());
    }
    let pp = Path::new(p);
    if pp.is_dir() {
        return Err("That is a folder, not a disc image.".into());
    }
    if !pp.exists() {
        return Err("No file at this path.".into());
    }
    crate::disc::identify(p).map_err(|e| {
        // "this is a different GameCube game (id X): the game needs ..." -> "This is a different GameCube game (id X)."
        let head = e.split(": the game").next().unwrap_or(&e).trim_end_matches('.');
        let mut c = head.chars();
        match c.next() {
            Some(f) => format!("{}{}.", f.to_uppercase(), c.as_str()),
            None => "This file can't be played.".into(),
        }
    })
}

/// The Slippi Launcher's login file, as dblclick.rs finds it (data_home.rs; its contents are never shown).
fn slippi_login_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MELEE_SETUP_SLIPPI_LOGIN").or_else(|| std::env::var_os("YOUGAME_SLIPPI_USER_JSON")).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    // as the double-click will: none in an agent or test run or a portable install
    crate::data_home::player_login(&[])
}

pub fn slippi_signed_in() -> bool {
    slippi_login_path().is_some_and(|p| p.is_file())
}

/// The folder the logs are in: `MELEE_LOG_FILE`'s, else the working directory (dblclick: the exe's; melee.log and
/// crash.rs's crashlogs/ are there).
fn logs_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("MELEE_LOG_FILE").filter(|p| !p.is_empty()) {
        if let Some(d) = Path::new(&p).parent().filter(|d| !d.as_os_str().is_empty()) {
            return d.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn open_folder(dir: &Path) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(dir).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(dir).spawn();
    if let Err(e) = r {
        eprintln!("setup: could not open the logs folder ({})", e.kind());
    }
}

/// Browse: dblclick's native "open file" dialog on Windows; zenity / kdialog elsewhere (when installed).
#[cfg(windows)]
fn browse(_current: &str) -> Option<String> {
    crate::dblclick::pick_disc().map(|p| p.display().to_string())
}

#[cfg(not(windows))]
fn browse(current: &str) -> Option<String> {
    use std::process::{Command, Stdio};
    let start = Path::new(current.trim()).parent().filter(|d| d.is_dir()).map(|d| format!("{}/", d.display())).unwrap_or_default();
    let tries: [(&str, Vec<String>); 2] = [
        ("zenity", vec!["--file-selection".into(), format!("--title={}", crate::dblclick::PICK_TITLE), "--file-filter=Disc images | *.iso *.gcm *.ISO *.GCM".into(), "--file-filter=All files | *".into(), format!("--filename={start}")]),
        ("kdialog", vec!["--getopenfilename".into(), if start.is_empty() { ".".into() } else { start.clone() }, "*.iso *.gcm|Disc images".into()]),
    ];
    for (cmd, args) in tries {
        match Command::new(cmd).args(&args).stdin(Stdio::null()).stderr(Stdio::null()).output() {
            Ok(o) if o.status.success() => {
                let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
                return (!p.is_empty()).then_some(p);
            }
            Ok(_) => return None, // cancelled
            Err(_) => continue,   // not installed
        }
    }
    eprintln!("setup: no file dialog here (zenity or kdialog): type the disc path instead");
    None
}

// ---------------------------------------------------------------------------------------------------------------
// The UI (one function, shared by the window and the offscreen screenshot)
// ---------------------------------------------------------------------------------------------------------------

const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x3D, 0x9A, 0xFF);
const BG: egui::Color32 = egui::Color32::from_rgb(0x15, 0x17, 0x1B);
const PANEL: egui::Color32 = egui::Color32::from_rgb(0x1E, 0x21, 0x27);
const TEXT: egui::Color32 = egui::Color32::from_rgb(0xE6, 0xE8, 0xEC);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x8E, 0x95, 0xA1);
const GOOD: egui::Color32 = egui::Color32::from_rgb(0x4C, 0xC3, 0x8A);
const BAD: egui::Color32 = egui::Color32::from_rgb(0xF0, 0x6A, 0x6A);

#[cfg(windows)]
const SHOW_AGAIN: &str = "Hold Shift as the game starts to see this window again.";
#[cfg(not(windows))]
const SHOW_AGAIN: &str = "Start with MELEE_SETUP=1 to see this window again.";

/// Logical window size (points): the height is a first guess, the window is then sized to the content.
const SIZE: (f32, f32) = (480.0, 720.0);
const MARGIN: (i8, i8) = (28, 22);

fn setup_ctx(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    fonts.font_data.insert("inter".into(), Arc::new(egui::FontData::from_static(melee_gx::ui_font::font_file(melee_gx::ui_font::FACE_SANS))));
    fonts.font_data.insert("inter-bold".into(), Arc::new(egui::FontData::from_static(melee_gx::ui_font::font_file(melee_gx::ui_font::FACE_SANS_BOLD))));
    fonts.font_data.insert("mono".into(), Arc::new(egui::FontData::from_static(melee_gx::ui_font::font_file(melee_gx::ui_font::FACE_MONO))));
    fonts.families.insert(egui::FontFamily::Proportional, vec!["inter".into(), "mono".into()]);
    fonts.families.insert(egui::FontFamily::Monospace, vec!["mono".into(), "inter".into()]);
    fonts.families.insert(egui::FontFamily::Name("bold".into()), vec!["inter-bold".into(), "inter".into()]);
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style()).clone();
    use egui::{FontFamily, FontId, TextStyle};
    style.text_styles = [
        (TextStyle::Heading, FontId::new(26.0, FontFamily::Name("bold".into()))),
        (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(15.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.slider_width = 300.0;
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = BG;
    v.extreme_bg_color = PANEL;
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = egui::CornerRadius::same(4);
    }
    v.widgets.inactive.bg_fill = PANEL;
    v.widgets.inactive.weak_bg_fill = PANEL;
    v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(0x2A, 0x2E, 0x36);
    v.widgets.hovered.bg_fill = egui::Color32::from_rgb(0x2A, 0x2E, 0x36);
    v.widgets.active.weak_bg_fill = egui::Color32::from_rgb(0x33, 0x38, 0x42);
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x3A, 0x3F, 0x48));
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x2C, 0x30, 0x38));
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
    style.visuals = v;
    ctx.set_style(style);
}

/// What the UI asks of the host this frame.
#[derive(Default)]
struct Asks {
    play: bool,
    browse: bool,
    open_logs: bool,
}

struct Ui {
    s: Settings,
    /// The disc status for `checked` (re-checked when the field changes).
    status: Result<(), String>,
    checked: String,
    signed_in: bool,
    ladder_server: String,
    ladder_notice: String,
    /// Show the field as a placeholder (screenshots).
    redact: bool,
    frame: u64,
    /// The content's height as last laid out (points).
    content_h: f32,
}

impl Ui {
    fn new(s: Settings) -> Ui {
        let status = disc_status(&s.iso);
        let checked = s.iso.clone();
        Ui { s, status, checked, ladder_server: crate::ladder_auth::saved_server(), ladder_notice: String::new(), signed_in: slippi_signed_in(), redact: std::env::var_os("MELEE_SETUP_REDACT").is_some_and(|v| v != "0"), frame: 0, content_h: SIZE.1 }
    }

    fn recheck(&mut self) {
        if self.checked != self.s.iso {
            self.status = disc_status(&self.s.iso);
            self.checked = self.s.iso.clone();
        }
    }

    fn section(ui: &mut egui::Ui, label: &str) {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(label).color(MUTED).size(12.5));
    }

    fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, items: &[(T, &str)]) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for &(v, name) in items {
                let on = *value == v;
                let text = egui::RichText::new(name).color(if on { egui::Color32::WHITE } else { TEXT });
                let b = egui::Button::new(text).fill(if on { ACCENT } else { PANEL }).min_size(egui::vec2(0.0, 30.0));
                if ui.add(b).clicked() {
                    *value = v;
                }
            }
        });
    }

    fn draw(&mut self, ctx: &egui::Context) -> Asks {
        let mut asks = Asks::default();
        self.frame += 1;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(MARGIN.0, MARGIN.1))).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.heading("GD's Melee");
            ui.add_space(2.0);

            Self::section(ui, "DISC IMAGE");
            ui.horizontal(|ui| {
                let browse_w = 92.0;
                let w = ui.available_width() - browse_w - ui.spacing().item_spacing.x;
                if self.redact && !self.s.iso.is_empty() {
                    let name = if self.status.is_ok() { "melee.iso" } else { "not-a-disc.iso" };
                    let mut shown = format!("~/.../{name}");
                    ui.add_sized([w, 30.0], egui::TextEdit::singleline(&mut shown).interactive(false).vertical_align(egui::Align::Center));
                } else {
                    ui.add_sized([w, 30.0], egui::TextEdit::singleline(&mut self.s.iso).hint_text("Choose your Melee disc (.iso or .gcm)").vertical_align(egui::Align::Center));
                }
                if ui.add_sized([browse_w, 30.0], egui::Button::new("Browse")).clicked() {
                    asks.browse = true;
                }
            });
            self.recheck();
            ui.horizontal(|ui| {
                let (col, text) = match &self.status {
                    Ok(()) => (GOOD, "Melee NTSC 1.02 found".to_string()),
                    Err(e) if self.s.iso.trim().is_empty() => (MUTED, e.clone()),
                    Err(e) => (BAD, e.clone()),
                };
                let (r, p) = ui.allocate_painter(egui::vec2(10.0, 18.0), egui::Sense::hover());
                p.circle_filled(r.rect.center(), 4.0, col);
                ui.add(egui::Label::new(egui::RichText::new(text).color(if col == MUTED { MUTED } else { col })).wrap());
            });
            // the hint's line is kept in every state, so the window is one height whatever the disc says
            let hint = if self.status.is_err() && !self.s.iso.trim().is_empty() { "Needs Melee NTSC 1.02 (USA) as a plain .iso or .gcm." } else { " " };
            ui.add(egui::Label::new(egui::RichText::new(hint).color(MUTED).size(12.5)).truncate());

            Self::section(ui, "DISPLAY");
            Self::choice(ui, &mut self.s.display, &[(DisplayMode::Fullscreen, "Fullscreen"), (DisplayMode::Borderless, "Borderless"), (DisplayMode::Window, "Window")]);
            Self::section(ui, "ASPECT");
            Self::choice(ui, &mut self.s.widescreen, &[(true, "Widescreen"), (false, "4:3")]);
            Self::section(ui, "QUALITY");
            Self::choice(ui, &mut self.s.quality, &[(Quality::Auto, "Auto"), (Quality::Low, "Low"), (Quality::Medium, "Medium"), (Quality::High, "High")]);
            Self::section(ui, "VOLUME");
            let mut vol = self.s.volume as u32;
            ui.add(egui::Slider::new(&mut vol, 0..=100).show_value(true).trailing_fill(true));
            self.s.volume = vol as u8;

            ui.add_space(6.0);
            ui.checkbox(&mut self.s.save_replays, "Save every match as a replay");
            ui.checkbox(&mut self.s.show_fps, "Show FPS");
            ui.checkbox(&mut self.s.skip_window, "Skip this window next time").on_hover_text(SHOW_AGAIN);
            if self.s.skip_window {
                ui.label(egui::RichText::new(SHOW_AGAIN).color(MUTED).size(12.5));
            }

            ui.add_space(6.0);
            if self.signed_in {
                ui.label(egui::RichText::new("Slippi: signed in").color(GOOD));
            } else {
                ui.add(egui::Label::new(egui::RichText::new("Slippi: not signed in. Sign in once in the Slippi Launcher to play online.").color(MUTED)).wrap());
            }

            ui.collapsing("Ladder server", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.ladder_server).hint_text("melee.rs").char_limit(270));
                    if ui.button("Save").clicked() {
                        self.ladder_notice = match crate::ladder_auth::save_server(&self.ladder_server) {
                            Ok(()) => "Saved".into(),
                            Err(e) => e,
                        };
                    }
                });
                if !self.ladder_notice.is_empty() {
                    ui.label(&self.ladder_notice);
                }
            });
            ui.add_space(10.0);
            let ok = self.status.is_ok();
            let play = egui::Button::new(egui::RichText::new("PLAY").size(22.0).family(egui::FontFamily::Name("bold".into())).color(if ok { egui::Color32::WHITE } else { MUTED }))
                .fill(if ok { ACCENT } else { PANEL })
                .corner_radius(8.0);
            let w = ui.available_width();
            let r = ui.add_enabled_ui(ok, |ui| ui.add_sized([w, 52.0], play)).inner;
            if ok && self.frame <= 2 && ctx.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
            if r.clicked() {
                asks.play = true;
            }
            // Enter plays from anywhere but a text field being typed in (where it ends the edit)
            let typing = ctx.wants_keyboard_input();
            if ok && !typing && !r.has_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                asks.play = true;
            }
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                if ui.add(egui::Label::new(egui::RichText::new("Open logs folder").color(MUTED).size(12.5).underline()).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    asks.open_logs = true;
                }
            });
            // the content's height (points, margins included): the window is sized to it
            self.content_h = ui.min_rect().height() + MARGIN.1 as f32 * 2.0;
            });
        });
        asks
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------------------------------------------

struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: egui_wgpu::Renderer,
}

struct App {
    ui: Ui,
    ctx: egui::Context,
    window: Option<Arc<winit::window::Window>>,
    state: Option<egui_winit::State>,
    gpu: Option<Gpu>,
    result: Option<Settings>,
    /// MELEE_SETUP_AUTOPLAY: press PLAY at this frame.
    autoplay: Option<u64>,
    failed: bool,
}

fn make_gpu(window: Arc<winit::window::Window>) -> Result<Gpu, String> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
    let surface = instance.create_surface(window.clone()).map_err(|e| format!("surface: {e}"))?;
    // the low-power adapter: the window is tiny, and an integrated GPU wakes faster and costs less
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, compatible_surface: Some(&surface), force_fallback_adapter: false })).map_err(|e| format!("no GPU adapter: {e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("setup window"), required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()), ..Default::default() })).map_err(|e| format!("device: {e}"))?;
    let caps = surface.get_capabilities(&adapter);
    // only formats the device can use (Mesa anv on Wayland lists Rgba16Unorm first; gfx.rs does the same)
    let usable = |f: &wgpu::TextureFormat| device.features().contains(f.required_features());
    let format = caps.formats.iter().copied().find(|f| !f.is_srgb() && usable(f)).or_else(|| caps.formats.iter().copied().find(usable)).ok_or("the surface reports no usable format")?;
    let size = window.inner_size();
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: size.width.max(1),
        height: size.height.max(1),
        // drawn on events only, so vsync buys nothing; a hidden window then never blocks a present
        present_mode: wgpu::PresentMode::AutoNoVsync,
        desired_maximum_frame_latency: 2,
        alpha_mode: caps.alpha_modes[0],
        view_formats: vec![],
    };
    surface.configure(&device, &config);
    let renderer = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());
    Ok(Gpu { surface, device, queue, config, renderer })
}

/// Tessellate and draw one egui frame into `view`.
fn paint(renderer: &mut egui_wgpu::Renderer, device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, size: [u32; 2], ctx: &egui::Context, out: egui::FullOutput) -> wgpu::CommandEncoder {
    let ppp = out.pixels_per_point;
    let jobs = ctx.tessellate(out.shapes, ppp);
    for (id, delta) in &out.textures_delta.set {
        renderer.update_texture(device, queue, *id, delta);
    }
    let sd = egui_wgpu::ScreenDescriptor { size_in_pixels: size, pixels_per_point: ppp };
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("setup window") });
    let cmds = renderer.update_buffers(device, queue, &mut enc, &jobs, &sd);
    {
        let bg = BG.to_normalized_gamma_f32();
        let mut pass = enc
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("setup window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: bg[0] as f64, g: bg[1] as f64, b: bg[2] as f64, a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &sd);
    }
    queue.submit(cmds);
    for id in &out.textures_delta.free {
        renderer.free_texture(id);
    }
    enc
}

impl App {
    fn redraw(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let (Some(window), Some(state)) = (self.window.clone(), self.state.as_mut()) else { return };
        let raw = state.take_egui_input(&window);
        let mut asks = Asks::default();
        let ui = &mut self.ui;
        let out = self.ctx.run(raw, |ctx| asks = ui.draw(ctx));
        state.handle_platform_output(&window, out.platform_output.clone());
        let repaint = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay);
        if let Some(g) = self.gpu.as_mut() {
            match g.surface.get_current_texture() {
                Ok(frame) => {
                    let view = frame.texture.create_view(&Default::default());
                    let enc = paint(&mut g.renderer, &g.device, &g.queue, &view, [g.config.width, g.config.height], &self.ctx, out);
                    g.queue.submit([enc.finish()]);
                    window.pre_present_notify();
                    frame.present();
                }
                Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                    g.surface.configure(&g.device, &g.config);
                    window.request_redraw();
                }
                Err(e) => eprintln!("setup: frame: {e}"),
            }
        }
        match repaint {
            Some(d) if d.is_zero() => window.request_redraw(),
            Some(d) if d < std::time::Duration::from_secs(3600) => event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(std::time::Instant::now() + d)),
            _ => event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait),
        }
        // size the window to its content (first frames only: a resize by the player then stands)
        if self.ui.frame <= 3 {
            let have = window.inner_size().to_logical::<f32>(window.scale_factor()).height;
            if (have - self.ui.content_h).abs() > 1.0 && self.ui.content_h > 100.0 {
                let w = window.inner_size().to_logical::<f32>(window.scale_factor()).width;
                let _ = window.request_inner_size(winit::dpi::LogicalSize::new(w, self.ui.content_h.ceil()));
            }
            window.request_redraw();
        }
        if let Some(n) = self.autoplay {
            if self.ui.frame >= n {
                if self.ui.status.is_ok() {
                    eprintln!("setup: MELEE_SETUP_AUTOPLAY: PLAY");
                    asks.play = true;
                } else {
                    eprintln!("setup: MELEE_SETUP_AUTOPLAY: the disc is not valid ({}); closing", self.ui.status.as_ref().unwrap_err());
                    self.finish(event_loop, None);
                    return;
                }
            } else {
                window.request_redraw();
            }
        }
        if asks.browse {
            if let Some(p) = browse(&self.ui.s.iso) {
                self.ui.s.iso = p;
                self.ui.recheck();
            }
            window.request_redraw();
        }
        if asks.open_logs {
            open_folder(&logs_dir());
        }
        if asks.play && self.ui.status.is_ok() {
            let s = self.ui.s.clone();
            self.finish(event_loop, Some(s));
        }
    }

    fn finish(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, result: Option<Settings>) {
        self.result = result;
        // everything that holds the window goes before the loop returns (the game reuses the loop)
        self.gpu = None;
        self.state = None;
        self.window = None;
        event_loop.exit();
    }
}

impl winit::application::ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let hidden = melee_platform::window_hidden();
        let title = std::env::var("MELEE_WINDOW_TITLE").ok().filter(|t| !t.is_empty()).unwrap_or_else(|| "GD's Melee".into());
        let attrs = winit::window::Window::default_attributes()
            .with_title(title)
            .with_inner_size(winit::dpi::LogicalSize::new(SIZE.0, SIZE.1))
            .with_min_inner_size(winit::dpi::LogicalSize::new(400.0, 400.0))
            .with_visible(!hidden)
            .with_active(std::env::var_os("MELEE_WINDOW_UNFOCUSED").is_none());
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("setup: window: {e}");
                self.failed = true;
                event_loop.exit();
                return;
            }
        };
        match make_gpu(window.clone()) {
            Ok(g) => {
                let max = g.device.limits().max_texture_dimension_2d as usize;
                self.state = Some(egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(max)));
                self.gpu = Some(g);
            }
            Err(e) => {
                eprintln!("setup: {e}");
                self.failed = true;
                event_loop.exit();
                return;
            }
        }
        window.request_redraw();
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, _id: winit::window::WindowId, event: winit::event::WindowEvent) {
        use winit::event::WindowEvent;
        let Some(window) = self.window.clone() else { return };
        match &event {
            WindowEvent::CloseRequested => {
                self.finish(event_loop, None);
                return;
            }
            WindowEvent::Resized(sz) => {
                if let Some(g) = self.gpu.as_mut() {
                    g.config.width = sz.width.max(1);
                    g.config.height = sz.height.max(1);
                    g.surface.configure(&g.device, &g.config);
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                self.redraw(event_loop);
                return;
            }
            _ => {}
        }
        if let Some(st) = self.state.as_mut() {
            if st.on_window_event(&window, &event).repaint {
                window.request_redraw();
            }
        }
    }
}

/// Show the window with `defaults`; the chosen settings when PLAY is pressed, None when the window is closed
/// (or cannot open).
pub fn run(defaults: Settings) -> Option<Settings> {
    let ctx = egui::Context::default();
    setup_ctx(&ctx);
    let mut app = App {
        ui: Ui::new(defaults),
        ctx,
        window: None,
        state: None,
        gpu: None,
        result: None,
        autoplay: std::env::var("MELEE_SETUP_AUTOPLAY").ok().and_then(|v| v.trim().parse().ok()),
        failed: false,
    };
    eprintln!("setup: window (disc {}, slippi {})", if app.ui.status.is_ok() { "ok" } else { "not ok" }, if app.ui.signed_in { "signed in" } else { "not signed in" });
    let r = melee_platform::with_event_loop(|el| {
        el.set_control_flow(winit::event_loop::ControlFlow::Wait);
        use winit::platform::run_on_demand::EventLoopExtRunOnDemand;
        el.run_app_on_demand(&mut app)
    });
    match r {
        Ok(Ok(())) => {}
        Ok(Err(e)) | Err(e) => {
            eprintln!("setup: event loop: {e}");
            return None;
        }
    }
    if app.failed {
        eprintln!("setup: the window could not open");
    }
    app.result
}

// ---------------------------------------------------------------------------------------------------------------
// Offscreen picture of the window (tests / docs): no window, no compositor
// ---------------------------------------------------------------------------------------------------------------

/// Draw the window's contents for `s` at `scale` into an offscreen texture and save it as a PNG.
pub fn screenshot(s: Settings, path: &Path, scale: f32) -> Result<(u32, u32), String> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, compatible_surface: None, force_fallback_adapter: false })).map_err(|e| format!("no GPU adapter: {e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).map_err(|e| format!("device: {e}"))?;
    let ctx = egui::Context::default();
    setup_ctx(&ctx);
    let mut ui = Ui::new(s);
    let raw = |hp: f32| egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE.0, hp))),
        viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(scale), ..Default::default() })).collect(),
        ..Default::default()
    };
    // passes at the first-guess size (egui sizes some widgets from the previous frame; focus lands on PLAY), then at
    // the content's height, as the window does; every texture upload is kept for the one paint
    let mut out: Option<egui::FullOutput> = None;
    let mut hp = SIZE.1;
    for pass in 0..6 {
        if pass == 3 {
            hp = ui.content_h.ceil();
        }
        let mut o = ctx.run(raw(hp), |c| {
            ui.draw(c);
        });
        if let Some(prev) = out.take() {
            let mut set = prev.textures_delta.set;
            set.extend(o.textures_delta.set.drain(..));
            o.textures_delta.set = set;
        }
        out = Some(o);
    }
    let out = out.expect("passes");
    let (w, h) = ((SIZE.0 * scale).round() as u32, (hp * scale).round() as u32);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("setup shot"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let mut renderer = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());
    let enc = paint(&mut renderer, &device, &queue, &view, [w, h], &ctx, out);
    let row = (w * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor { label: Some("setup shot"), size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut enc = enc;
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("poll: {e}"))?;
    let data = slice.get_mapped_range();
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        px.extend_from_slice(&data[y * row as usize..y * row as usize + w as usize * 4]);
    }
    drop(data);
    buf.unmap();
    melee_platform::gfx::write_png(path, w, h, &px)?;
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_presets() {
        assert_eq!(Quality::Auto.preset(), None);
        assert_eq!(Quality::Low.preset(), Some((1, 1)));
        assert_eq!(Quality::Medium.preset(), Some((2, 2)));
        assert_eq!(Quality::High.preset(), Some((3, 4)));
        for q in Quality::ALL {
            let (s, m) = q.preset().map_or((None, None), |(s, m)| (Some(s), Some(m)));
            assert_eq!(Quality::from_knobs(s, m), q);
        }
        // no msaa reads as msaa 1; a pair of no preset is none of the buttons
        assert_eq!(Quality::from_knobs(Some(1), None), Quality::Low);
        assert_eq!(Quality::from_knobs(None, Some(1)), Quality::Auto);
        for (s, m) in [(Some(5), 8), (Some(1), 4), (None, 4)] {
            assert_eq!(Quality::from_knobs(s, Some(m)), Quality::Custom);
        }
        // Auto sets neither knob; a preset sets both, as display.rs reads them
        let mut s = Settings { quality: Quality::Auto, ..Default::default() };
        let env = s.to_env();
        assert!(env.iter().any(|(k, v)| *k == "MELEE_RENDER_SCALE" && v.is_none()));
        assert!(env.iter().any(|(k, v)| *k == "MELEE_MSAA" && v.is_none()));
        s.quality = Quality::High;
        let rows = s.to_env();
        let mut file = |k: &str| match k {
            "render_scale" => rows.iter().find(|(r, _)| *r == "MELEE_RENDER_SCALE").and_then(|(_, v)| v.clone()),
            "msaa" => rows.iter().find(|(r, _)| *r == "MELEE_MSAA").and_then(|(_, v)| v.clone()),
            _ => None,
        };
        let d = crate::display::Display::resolve(&[], &mut file).unwrap();
        assert_eq!((d.render_scale, d.msaa), (Some(3), 4));
    }

    #[test]
    fn env_mapping_round_trip() {
        let all = [
            Settings::default(),
            Settings { iso: "/x/y.iso".into(), display: DisplayMode::Fullscreen, widescreen: false, quality: Quality::Low, volume: 0, save_replays: false, show_fps: true, skip_window: true },
            Settings { iso: String::new(), display: DisplayMode::Borderless, widescreen: true, quality: Quality::Medium, volume: 37, save_replays: true, show_fps: false, skip_window: false },
            Settings { display: DisplayMode::Window, quality: Quality::High, volume: 100, ..Default::default() },
        ];
        for s in all {
            let env = s.to_env();
            let mut look = |k: &str| env.iter().find(|(ek, _)| *ek == k).and_then(|(_, v)| v.clone());
            // from a base that differs everywhere it can
            let base = Settings { iso: "other".into(), display: DisplayMode::Borderless, widescreen: !s.widescreen, quality: Quality::Medium, volume: 50, save_replays: !s.save_replays, show_fps: !s.show_fps, skip_window: !s.skip_window };
            let mut back = Settings::from_env(&base, &mut look);
            // widescreen is not in the environment record (settings.cfg's Aspect ratio holds it): the base's stays
            assert_eq!(back.widescreen, base.widescreen);
            back.widescreen = s.widescreen;
            if s.iso.is_empty() {
                // no disc: no key, the base's path stays
                assert_eq!(back.iso, "other");
                back.iso.clear();
            }
            assert_eq!(back, s);
        }
    }

    #[test]
    fn env_values_the_engine_reads() {
        let s = Settings { iso: " /d/m.iso ".into(), display: DisplayMode::Borderless, widescreen: true, quality: Quality::Medium, volume: 250, save_replays: true, show_fps: true, skip_window: false };
        let env = s.to_env();
        let get = |k: &str| env.iter().find(|(ek, _)| *ek == k).and_then(|(_, v)| v.clone());
        assert_eq!(get("GW_ISO_VANILLA").as_deref(), Some("/d/m.iso"));
        assert_eq!(get("MELEE_FULLSCREEN").as_deref(), Some("borderless"));
        assert_eq!(get("MELEE_WIDESCREEN"), None);
        assert_eq!(get("MELEE_RENDER_SCALE").as_deref(), Some("2"));
        assert_eq!(get("MELEE_MSAA").as_deref(), Some("2"));
        assert_eq!(get("MELEE_VOLUME").as_deref(), Some("100"));
        assert_eq!(get("MELEE_SLP_RECORD").as_deref(), Some("auto"));
        assert_eq!(get("MELEE_SHOW_FPS").as_deref(), Some("1"));
        // display.rs parses what we write
        let mut d = |k: &str| match k {
            "fullscreen" => get("MELEE_FULLSCREEN"),
            "widescreen" => get("MELEE_WIDESCREEN"),
            _ => None,
        };
        let d = crate::display::Display::resolve(&[], &mut d).unwrap();
        assert!(d.widescreen && d.fullscreen == melee_platform::FullscreenMode::Borderless);
        for (m, want) in [(DisplayMode::Fullscreen, melee_platform::FullscreenMode::Exclusive), (DisplayMode::Window, melee_platform::FullscreenMode::Off)] {
            let e = Settings { display: m, ..Default::default() }.to_env();
            let v = e.iter().find(|(k, _)| *k == "MELEE_FULLSCREEN").and_then(|(_, v)| v.clone());
            assert_eq!(melee_platform::FullscreenMode::parse(v.as_deref().unwrap()), Some(want));
        }
        // off: no MELEE_SHOW_FPS at all (any value is on), MELEE_SLP_RECORD=off (dblclick then adds no --slp)
        let off = Settings { save_replays: false, show_fps: false, ..Default::default() }.to_env();
        assert!(off.iter().any(|(k, v)| *k == "MELEE_SHOW_FPS" && v.is_none()));
        assert!(off.iter().any(|(k, v)| *k == "MELEE_SLP_RECORD" && v.as_deref() == Some("off")));
    }

    #[test]
    fn store_files() {
        let s = Settings { iso: "C:\\Spiele und Filme\\Mel\u{e9}e.iso".into(), display: DisplayMode::Fullscreen, quality: Quality::High, volume: 12, save_replays: false, ..Default::default() };
        // settings.txt keeps the lines that are not ours and an older window's rows, replaces ours, drops ours that are
        // now unset, and an older window's MELEE_WIDESCREEN (settings.cfg's Aspect ratio holds it now)
        let old = "# slow PC\nMELEE_VRR=off\nMELEE_SHOW_FPS=1\nMELEE_FULLSCREEN=off\nMELEE_WIDESCREEN=0\n";
        assert_eq!(merge_settings(old, &s), "# slow PC\nMELEE_VRR=off\nMELEE_FULLSCREEN=off\nMELEE_SLP_RECORD=off\nMELEE_SETUP_SKIP=0\n");
        // read back from the files on disk (iso-path.txt keeps spaces and Unicode)
        let dir = std::env::temp_dir().join(format!("setupwin_store_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(crate::dblclick::SETTINGS_FILE), old).unwrap();
        store_save(&dir, &s).unwrap();
        let back = store_load(&dir);
        let get = |k: &str| back.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.as_str());
        assert_eq!([get("GW_ISO_VANILLA"), get("MELEE_SLP_RECORD"), get("MELEE_VRR")], [Some(s.iso.as_str()), Some("off"), Some("off")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A row changed here is the player's newest choice; one left alone is not saved, so what the game saved holds.
    #[test]
    fn only_changed_rows_are_saved() {
        // a pair picked in the game, which is no preset
        let was = Settings { quality: Quality::Custom, ..Default::default() };
        let saved = |s: Settings| s.changed(&was).into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ");
        assert_eq!(saved(was.clone()), "");
        assert_eq!(saved(Settings { display: DisplayMode::Window, show_fps: true, ..was.clone() }), "MELEE_FULLSCREEN=off");
        assert_eq!(saved(Settings { quality: Quality::Low, volume: 70, ..was.clone() }), "MELEE_RENDER_SCALE=1 MELEE_MSAA=1 MELEE_VOLUME=70");
        // Auto: the game's own defaults
        assert_eq!(saved(Settings { quality: Quality::Auto, ..was.clone() }), "MELEE_RENDER_SCALE=auto MELEE_MSAA=1");
    }

    #[test]
    fn first_run_defaults() {
        let d = Settings::default();
        // widescreen: not set in the environment; the game's own default is the window's (16:9)
        assert!(!d.to_env().iter().any(|(n, _)| *n == "MELEE_WIDESCREEN"));
        assert!(d.widescreen && crate::display::resolve_aspect(&[], &mut |_| None, &|_| None).unwrap().wide());
        // an empty settings.txt / iso-path.txt and no environment give exactly these
        let mut none = |_: &str| None;
        assert_eq!(Settings::from_env(&d, &mut none), d);
    }

    #[test]
    fn disc_lines() {
        assert_eq!(disc_status("  "), Err("Choose your disc image to play.".into()));
        assert_eq!(disc_status("/definitely/not/here.iso"), Err("No file at this path.".into()));
        let dir = std::env::temp_dir().join(format!("setupwin_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(disc_status(dir.to_str().unwrap()), Err("That is a folder, not a disc image.".into()));
        let f = dir.join("fake.iso");
        let mut h = vec![0u8; 0x0020_0000];
        h[..6].copy_from_slice(b"GALE01");
        h[7] = 1;
        h[0x1C..0x20].copy_from_slice(&[0xC2, 0x33, 0x9F, 0x3D]);
        std::fs::write(&f, &h).unwrap();
        let e = disc_status(f.to_str().unwrap()).unwrap_err();
        assert!(e.starts_with("This is Melee NTSC 1.01") && !e.contains("the game needs"), "{e}");
        h[..6].copy_from_slice(b"GTKE51");
        std::fs::write(&f, &h).unwrap();
        assert!(disc_status(f.to_str().unwrap()).unwrap_err().starts_with("This is a different GameCube game"));
        h[..6].copy_from_slice(b"GALE01");
        h[7] = 2;
        std::fs::write(&f, &h).unwrap();
        assert_eq!(disc_status(f.to_str().unwrap()), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
