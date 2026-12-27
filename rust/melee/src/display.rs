//! `melee play` display options: widescreen, fullscreen, window size, render scale, MSAA, vsync.
//!
//! Each option is resolved as: the command-line flag, else the environment (`MELEE_<KEY>`), else `settings.cfg`
//! beside the executable (`MELEE_SETTINGS_CFG` moves it; the C build's key=value file, see cfg.rs), else what our own
//! start files say (`MELEE_DEFAULT_<KEY>`: dblclick.rs, launcher_compat.rs), else the default. `--save-display` writes
//! the resolved values back to settings.cfg. The layers below (melee_gx's renderer, melee_platform's presenter) read
//! one answer (`melee_gx::run_setting`); the settings rows take a flag as its `MELEE_<KEY>` ([`setup`]).
//!
//! None of these reach the simulation: the headless engine (golden, gate) installs fixed view values of its own, and
//! the windowed view hooks (melee_engine view.rs) only shape cameras' projections and the render target, as the C
//! build's `gw_view_*` policy does. Notes: docs/rust-port/notes/display.md.
use melee_platform::FullscreenMode;

pub const HELP: &str = "\
display options (flag > MELEE_<KEY> env > settings.cfg key > default):
  --widescreen | --no-widescreen   the Aspect ratio's 16:9 entry on / off (below): Hor+ widescreen in matches, the C
                                   build's gw_view policy; the menus and the CSS stay 4:3 (pillarboxed).
  --fullscreen[=borderless|exclusive] | --windowed
                                   start fullscreen; Alt+Enter toggles at any time. Key `fullscreen`
                                   (off|borderless|exclusive), default off. Exclusive uses the monitor's largest mode.
  --window WxH                     window client size, default 1280x720 (1280x960 when the aspect is not 16:9). Key `window`
                                   (the overlay's Window size: windowed only, resizes at once).
  --render-scale N|auto            internal resolution, N x 480 lines (1..8); auto follows the window. Key
                                   `render_scale`, default auto.
  --msaa 1|2|4|8                   multisample anti-aliasing of the EFB pass (falls back to what the GPU supports).
                                   Key `msaa`, default 1 (off; auto render scale already supersamples small windows).
  --anisotropy 1|2|4|8|16          anisotropic filtering of the game's textures (presentation only; capped at what the
                                   GPU supports; off in low-spec mode). Key `anisotropy`, default 16.
  --vsync on|off                   Key `vsync`, default on.
  --widescreen-mode renderer|camera
                                   how widescreen widens: `renderer` (default) widens perspective draws in the
                                   renderer only, so the simulation is exactly a 4:3 run's; `camera` scales every
                                   camera's aspect as the C build does. Key `widescreen_mode`.
  --fps-cap N|off                  present at most N frames a second (the simulation stays at 60 Hz). Key `fps_cap`,
                                   default off (vsync on: the refresh rate; off: uncapped).
  --vrr auto|on|off                variable refresh (G-Sync / FreeSync): with vsync on, frames are capped a little
                                   under the refresh (144 Hz: 138). auto measures the swapchain for a few seconds.
                                   Key `vrr`, default auto.
  --interp on|off                  frame interpolation between ticks (render-only, for testing; one frame per tick
                                   when off). Key `interp`, default off.
  --interp-mode interpolate|extrapolate
                                   interpolate between the last two ticks (exact, one tick behind) or extrapolate
                                   past the newest (no added latency). Key `interp_mode`, default interpolate.
  --frame-latency 1|2|3            frames queued ahead of the display. Key `frame_latency`, default 2.
  --save-display                   write the resolved display options to settings.cfg.
Key `aspect` (env MELEE_ASPECT; the settings overlay's Aspect ratio, live): `16:9` (default) widescreen matches as
wide as the window (4:3..32:9), no bars and not stretched, the 4:3 menus pillarboxed; `4:3` the 4:3 frame as rendered;
`73:60` a 4:3 frame at Melee's authored camera shape; `stretch` a 4:3 frame over the whole window. Widescreen is the
16:9 entry: `--widescreen` / `--no-widescreen` > MELEE_ASPECT > MELEE_WIDESCREEN > settings.cfg `widescreen` (written
with `aspect`; an older file's alone still counts) > `aspect` > 16:9. Otherwise the content keeps its aspect, with
letterbox / pillarbox bars.";

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// The Aspect ratio entry ([`resolve_aspect`]); `widescreen` is `aspect.wide()`.
    pub aspect: melee_gx::render::PresentAspect,
    pub widescreen: bool,
    pub fullscreen: FullscreenMode,
    pub window: (u32, u32),
    /// None: auto.
    pub render_scale: Option<u32>,
    pub msaa: u32,
    /// Anisotropic filtering, 1 (off) / 2 / 4 / 8 / 16.
    pub anisotropy: u32,
    pub vsync: bool,
    /// Widescreen through the cameras (the C build's) instead of the renderer.
    pub camera_widescreen: bool,
    /// 0: no cap.
    pub fps_cap: u32,
    /// "auto" | "on" | "off".
    pub vrr: String,
    /// None: auto.
    pub interp: bool,
    pub extrapolate: bool,
    pub frame_latency: u32,
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "yes" | "true" => Some(true),
        "0" | "off" | "no" | "false" => Some(false),
        _ => None,
    }
}

fn parse_size(v: &str) -> Option<(u32, u32)> {
    let (a, b) = v.trim().split_once(['x', 'X'])?;
    let (w, h) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
    (w >= 160 && h >= 120 && w <= 16384 && h <= 16384).then_some((w, h))
}

fn parse_scale(v: &str) -> Option<Option<u32>> {
    let v = v.trim();
    if v.eq_ignore_ascii_case("auto") || v == "0" {
        return Some(None);
    }
    v.parse::<u32>().ok().filter(|&n| n >= 1).map(|n| Some(n.min(melee_gx::render::Renderer::MAX_SCALE)))
}

/// The anisotropy levels (an optional trailing `x`; `off` / 0 is 1).
pub(crate) fn parse_aniso(v: &str) -> Option<u32> {
    match v.trim().trim_end_matches(['x', 'X']).to_ascii_lowercase().as_str() {
        "0" | "1" | "off" => Some(1),
        "2" => Some(2),
        "4" => Some(4),
        "8" => Some(8),
        "16" => Some(16),
        _ => None,
    }
}

fn parse_msaa(v: &str) -> Option<u32> {
    match v.trim().trim_end_matches(['x', 'X']) {
        "0" | "1" | "off" => Some(1),
        "2" => Some(2),
        "4" => Some(4),
        "8" => Some(8),
        _ => None,
    }
}

impl Display {
    /// Resolve from `args` over `lookup` (a settings.cfg / env value by key; None when unset), with no environment
    /// told apart from the file (tests, the overlay's window row).
    pub fn resolve(args: &[String], lookup: &mut dyn FnMut(&str) -> Option<String>) -> Result<Self, String> {
        Self::resolve_env(args, lookup, &|_| None)
    }

    /// [`Display::resolve`] from `file` (settings.cfg only) and `env` (the `MELEE_<KEY>` value by key), the
    /// environment winning: the aspect entry needs to know which of two keys came from where ([`resolve_aspect`]).
    pub fn resolve_env(args: &[String], file: &mut dyn FnMut(&str) -> Option<String>, env: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
        let has = |k: &str| args.iter().any(|a| a == k);
        let bad = |k: &str, v: &str| format!("display: bad {k} value '{v}' (see melee play --help)");
        let aspect = resolve_aspect(args, file, env)?;
        let mut lookup = |k: &str| env(k).or_else(|| file(k)).or_else(|| env(&format!("default_{k}")));
        let widescreen = aspect.wide();
        let fs_flag = args.iter().find_map(|a| {
            if a == "--fullscreen" {
                Some("borderless".to_string())
            } else {
                a.strip_prefix("--fullscreen=").map(str::to_string)
            }
        });
        let fullscreen = if has("--windowed") {
            FullscreenMode::Off
        } else if let Some(v) = fs_flag.or_else(|| lookup("fullscreen")) {
            FullscreenMode::parse(&v).ok_or_else(|| bad("fullscreen", &v))?
        } else {
            FullscreenMode::Off
        };
        let window = match get("--window").or_else(|| lookup("window")) {
            Some(v) => parse_size(&v).ok_or_else(|| bad("window", &v))?,
            None if widescreen => (1280, 720),
            None => (1280, 960),
        };
        let render_scale = match get("--render-scale").or_else(|| lookup("render_scale")) {
            Some(v) => parse_scale(&v).ok_or_else(|| bad("render-scale", &v))?,
            None => None,
        };
        // a saved msaa never stops the game: one it cannot read is off, other counts round down (the renderer then
        // clamps to what the GPU supports); the command-line flag stays strict
        let msaa = match get("--msaa") {
            Some(v) => parse_msaa(&v).ok_or_else(|| bad("msaa", &v))?,
            None => match lookup("msaa") {
                Some(v) => parse_msaa(&v).unwrap_or_else(|| {
                    let n = v.trim().trim_end_matches(['x', 'X']).parse::<u32>().map_or(1, |n| [8u32, 4, 2, 1].into_iter().find(|&k| k <= n).unwrap_or(1));
                    eprintln!("display: saved msaa '{}' is not 1/2/4/8: using {n}", v.trim());
                    n
                }),
                None => 1,
            },
        };
        // a saved value it cannot read is the default (as msaa: a settings file never stops the game)
        let anisotropy = match get("--anisotropy") {
            Some(v) => parse_aniso(&v).ok_or_else(|| bad("anisotropy", &v))?,
            None => lookup("anisotropy").map_or(16, |v| {
                parse_aniso(&v).unwrap_or_else(|| {
                    eprintln!("display: saved anisotropy '{}' is not 1/2/4/8/16: using 16", v.trim());
                    16
                })
            }),
        };
        let vsync = match get("--vsync").or_else(|| lookup("vsync")) {
            Some(v) => parse_bool(&v).ok_or_else(|| bad("vsync", &v))?,
            None => true,
        };
        let camera_widescreen = match get("--widescreen-mode").or_else(|| lookup("widescreen_mode")) {
            Some(v) => match v.trim().to_ascii_lowercase().as_str() {
                "renderer" | "true" => false,
                "camera" | "c" => true,
                _ => return Err(bad("widescreen-mode", &v)),
            },
            None => false,
        };
        let fps_cap = match get("--fps-cap").or_else(|| lookup("fps_cap")) {
            Some(v) if matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "none" | "") => 0,
            Some(v) => v.trim().parse::<u32>().ok().filter(|&n| (20..=1000).contains(&n)).ok_or_else(|| bad("fps-cap", &v))?,
            None => 0,
        };
        let vrr = match get("--vrr").or_else(|| lookup("vrr")) {
            Some(v) => match melee_platform::main_loop::VrrMode::parse(&v) {
                Some(melee_platform::main_loop::VrrMode::Auto) => "auto",
                Some(melee_platform::main_loop::VrrMode::On) => "on",
                Some(melee_platform::main_loop::VrrMode::Off) => "off",
                None => return Err(bad("vrr", &v)),
            },
            None => "auto",
        }
        .to_string();
        let interp = match get("--interp").or_else(|| lookup("interp")) {
            // "auto" (an old saved value) now means off: interpolation only runs when explicitly on
            Some(v) if v.trim().eq_ignore_ascii_case("auto") => false,
            Some(v) => parse_bool(&v).ok_or_else(|| bad("interp", &v))?,
            None => false,
        };
        let extrapolate = match get("--interp-mode").or_else(|| lookup("interp_mode")) {
            Some(v) => melee_gx::interp::Mode::parse(&v).ok_or_else(|| bad("interp-mode", &v))? == melee_gx::interp::Mode::Extrapolate,
            None => false,
        };
        let frame_latency = match get("--frame-latency").or_else(|| lookup("frame_latency")) {
            Some(v) => v.trim().parse::<u32>().ok().filter(|n| (1..=3).contains(n)).ok_or_else(|| bad("frame-latency", &v))?,
            None => 2,
        };
        Ok(Display { aspect, widescreen, fullscreen, window, render_scale, msaa, anisotropy, vsync, camera_widescreen, fps_cap, vrr, interp, extrapolate, frame_latency })
    }

    /// Resolve against the real environment and settings.cfg.
    pub fn from_args(args: &[String]) -> Result<Self, String> {
        Self::resolve_env(args, &mut file_lookup(), &launch_env)
    }

    fn fullscreen_name(&self) -> &'static str {
        match self.fullscreen {
            FullscreenMode::Off => "off",
            FullscreenMode::Borderless => "borderless",
            FullscreenMode::Exclusive => "exclusive",
        }
    }

    /// The key=value rows settings.cfg keeps.
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        vec![
            ("aspect", self.aspect.name().to_string()),
            ("widescreen", (self.widescreen as u8).to_string()),
            ("fullscreen", self.fullscreen_name().to_string()),
            ("window", format!("{}x{}", self.window.0, self.window.1)),
            ("render_scale", self.render_scale.map_or("auto".to_string(), |n| n.to_string())),
            ("msaa", self.msaa.to_string()),
            ("anisotropy", self.anisotropy.to_string()),
            ("vsync", if self.vsync { "on" } else { "off" }.to_string()),
            ("widescreen_mode", if self.camera_widescreen { "camera" } else { "renderer" }.to_string()),
            ("fps_cap", if self.fps_cap == 0 { "off".to_string() } else { self.fps_cap.to_string() }),
            ("vrr", self.vrr.clone()),
            ("interp", if self.interp { "on" } else { "off" }.to_string()),
            ("interp_mode", if self.extrapolate { "extrapolate" } else { "interpolate" }.to_string()),
            ("frame_latency", self.frame_latency.to_string()),
        ]
    }

    /// The rows the command line decided: what the same start has without it (`bare`) differs. They count as the player's
    /// `MELEE_<KEY>` from then on, so the settings rows show what runs, and say why. Not what a flag only implies: a
    /// window's default size, and the aspect of `--no-widescreen` (its `widescreen` row carries it).
    fn typed(&self, args: &[String], bare: Option<Display>) -> Vec<(&'static str, String)> {
        let has = |flag: &str| args.iter().any(|a| a == flag);
        let bare = bare.map_or(Vec::new(), |b| b.rows());
        let implied = |k: &str| k == "window" && !has("--window") || k == "aspect" && has("--no-widescreen");
        self.rows().into_iter().filter(|row| !bare.contains(row) && !implied(row.0)).collect()
    }

    /// Export to the environment the lower layers read, and to melee_engine's view state.
    pub fn apply(&self) {
        for (k, v) in self.rows() {
            std::env::set_var(format!("MELEE_RUN_{}", k.to_ascii_uppercase()), v);
        }
        melee_engine::view::set_camera_mode(self.camera_widescreen);
        melee_engine::view::set_widescreen(self.widescreen);
        melee_engine::view::set_window(self.window.0, self.window.1);
        // the session's sim view, decided now from the options (not the live window); netplay / a replay may replace it
        melee_engine::view::set_sim_view(melee_engine::view::local_sim_view());
    }

    /// `--save-display`: write [`Display::rows`] to settings.cfg.
    pub fn save(&self) -> Result<std::path::PathBuf, String> {
        let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
        for (k, v) in self.rows() {
            s.set_str(k, &v);
            if !s.last_save_ok() {
                return Err(format!("could not write {}", s.path().display()));
            }
        }
        Ok(s.path().to_path_buf())
    }

    pub fn summary(&self) -> String {
        self.rows().iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")
    }

    /// The platform window config for `title`.
    pub fn window_config(&self, title: String, active: bool) -> melee_platform::WindowConfig {
        melee_platform::WindowConfig { title, width: self.window.0, height: self.window.1, active, fullscreen: self.fullscreen, overlay: crate::cfg::flag("overlay", false) }
    }
}

/// `MELEE_<KEY>`: the player's, or a command line's (an empty value is no value, as cfg.rs reads it).
pub fn launch_env(k: &str) -> Option<String> {
    std::env::var(format!("MELEE_{}", k.to_ascii_uppercase())).ok().filter(|v| !v.trim().is_empty())
}

/// settings.cfg alone (no environment), by key; an empty value is unset.
fn file_lookup() -> impl FnMut(&str) -> Option<String> {
    let mut s = melee_data::settings::Settings::with_env(melee_data::settings::default_path(), Box::new(|_| None));
    move |k| {
        let v = s.str_or(k, "");
        (!v.trim().is_empty()).then_some(v)
    }
}

/// The Aspect ratio entry (melee_gx `PresentAspect`; the settings overlay's row, settings.cfg `aspect`). "16:9" is the
/// renderer's widescreen (Hor+ matches as wide as the window, no bars, not stretched) and the default; 4:3, 73:60 and
/// stretch are a 4:3 frame fitted their way. The old separate widescreen setting is the 16:9 entry on or off:
///   1. `--widescreen` is 16:9; `--no-widescreen` the 4:3 entry `aspect` names (else 4:3);
///   2. `MELEE_ASPECT` (a readable one) is the entry;
///   3. `MELEE_WIDESCREEN` (a launcher's, e.g. Melee Unlocked's) as the flags;
///   4. settings.cfg `widescreen` as the flags: the overlay writes it with `aspect`, so they agree; a file from before
///      this row has it alone (widescreen=1, or 0 = 4:3), or with an `aspect` from the a8 row (widescreen=1 and any
///      aspect was a wide match: 16:9; widescreen=0 keeps that aspect);
///   5. settings.cfg `aspect` alone;
///   6. nothing saved: a start file's widescreen (`MELEE_DEFAULT_WIDESCREEN`) as the flags;
///   7. else 16:9 (owner, Dec 12: "16:9, no black bars, not stretched").
/// `file` is settings.cfg alone, `env` the environment. Presentation only: the sim never sees any of it (display.md).
/// Err: a bad widescreen value (strict, as before); an unreadable `aspect` counts as unset ([`unreadable_aspect`]
/// logs it), so an unreadable `MELEE_ASPECT` leaves the file's.
pub fn resolve_aspect(args: &[String], file: &mut dyn FnMut(&str) -> Option<String>, env: &dyn Fn(&str) -> Option<String>) -> Result<melee_gx::render::PresentAspect, String> {
    use melee_gx::render::PresentAspect;
    let file_aspect = file("aspect").and_then(|v| PresentAspect::parse(&v));
    let env_aspect = env("aspect").and_then(|v| PresentAspect::parse(&v));
    let saved = env_aspect.or(file_aspect);
    // the entry when widescreen is off: the saved 4:3-frame shape, else 4:3
    let narrow = || saved.filter(|a| !a.wide()).unwrap_or(PresentAspect::FourThree);
    let pick = |wide: bool| if wide { PresentAspect::Wide } else { narrow() };
    if args.iter().any(|a| a == "--widescreen") {
        return Ok(PresentAspect::Wide);
    }
    if args.iter().any(|a| a == "--no-widescreen") {
        return Ok(narrow());
    }
    if let Some(a) = env_aspect {
        return Ok(a);
    }
    // MELEE_WIDESCREEN, else settings.cfg's, else a start file's
    let start = || env("default_widescreen").filter(|_| file_aspect.is_none());
    if let Some(v) = env("widescreen").or_else(|| file("widescreen")).or_else(start) {
        let on = parse_bool(&v).ok_or_else(|| format!("display: bad widescreen value '{v}' (see melee play --help)"))?;
        return Ok(pick(on));
    }
    Ok(file_aspect.unwrap_or(PresentAspect::Wide))
}

/// A saved / environment `aspect` that is not one of the entries (logged once at start-up; it counts as unset).
fn unreadable_aspect() -> Option<String> {
    crate::cfg::text("aspect").filter(|v| melee_gx::render::PresentAspect::parse(v).is_none())
}

/// The entry the settings overlay's row (and the setup window) starts at: the launch's resolution (the environment, then
/// settings.cfg). A bad widescreen value shows 16:9 (the game would not have started with it).
pub fn aspect_setting() -> melee_gx::render::PresentAspect {
    resolve_aspect(&[], &mut file_lookup(), &launch_env).unwrap_or(melee_gx::render::PresentAspect::Wide)
}

/// Save an Aspect ratio pick to settings.cfg: `aspect` and the `widescreen` key launchers and older builds read,
/// together, so the two never disagree.
pub fn save_aspect(s: &mut melee_data::settings::Settings, a: melee_gx::render::PresentAspect) {
    s.set_str("aspect", a.name());
    s.set_str("widescreen", if a.wide() { "1" } else { "0" });
}

/// The setup window's Widescreen / 4:3 choice (setup_window.rs), kept in settings.cfg as the Aspect ratio row keeps
/// it. Writes only when it changes the saved entry: off keeps a saved 73:60 / stretch (the window's "4:3" means
/// "not widescreen"), on is 16:9.
pub fn save_widescreen_choice(wide: bool) {
    use melee_gx::render::PresentAspect;
    let now = resolve_aspect(&[], &mut file_lookup(), &|_| None).unwrap_or(PresentAspect::Wide);
    if now.wide() == wide {
        return;
    }
    let to = if wide { PresentAspect::Wide } else { PresentAspect::FourThree };
    save_aspect(&mut melee_data::settings::Settings::with_env(melee_data::settings::default_path(), Box::new(|_| None)), to);
}

#[cfg(test)]
mod aspect_tests {
    use super::resolve_aspect;
    use melee_gx::render::PresentAspect;

    /// The entry from (flags, MELEE_ASPECT, MELEE_WIDESCREEN, saved aspect, saved widescreen).
    fn entry(args: &[&str], env_aspect: Option<&str>, env_wide: Option<&str>, aspect: Option<&str>, wide: Option<&str>) -> Result<PresentAspect, String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let env = move |k: &str| match k {
            "aspect" => env_aspect.map(str::to_string),
            "widescreen" => env_wide.map(str::to_string),
            _ => None,
        };
        let mut file = |k: &str| match k {
            "aspect" => aspect.map(str::to_string),
            "widescreen" => wide.map(str::to_string),
            _ => None,
        };
        resolve_aspect(&args, &mut file, &env)
    }

    #[test]
    fn new_installs_get_16_9_and_saved_settings_keep_theirs() {
        use PresentAspect::*;
        let e = |a: Option<&str>, w: Option<&str>| entry(&[], None, None, a, w).unwrap();
        // nothing saved (a new install, or one that never saved either key)
        assert_eq!(e(None, None), Wide);
        // before the a8 row: only `widescreen`
        assert_eq!(e(None, Some("1")), Wide);
        assert_eq!(e(None, Some("0")), FourThree);
        // the a8 row alone (widescreen never saved: it was off)
        assert_eq!(e(Some("4:3"), None), FourThree);
        assert_eq!(e(Some("73:60"), None), Melee);
        assert_eq!(e(Some("stretch"), None), Stretch);
        // the a8 row with the old widescreen row: widescreen=1 was a wide match whatever the aspect
        for a in ["4:3", "73:60", "stretch"] {
            assert_eq!(e(Some(a), Some("1")), Wide, "{a}");
        }
        assert_eq!(e(Some("73:60"), Some("0")), Melee);
        assert_eq!(e(Some("stretch"), Some("0")), Stretch);
        // what the new row writes (both keys)
        assert_eq!(e(Some("16:9"), Some("1")), Wide);
        assert_eq!(e(Some("4:3"), Some("0")), FourThree);
        // hand edits: aspect alone, or a widescreen=0 beside 16:9 (the widescreen key decides: 4:3)
        assert_eq!(e(Some("16:9"), None), Wide);
        assert_eq!(e(Some("16:9"), Some("0")), FourThree);
        // an unreadable aspect is unset
        assert_eq!(e(Some("16:10"), None), Wide);
        assert_eq!(e(Some("16:10"), Some("0")), FourThree);
        // a bad widescreen value stops the game, as before
        assert!(entry(&[], None, None, None, Some("maybe")).is_err());
    }

    #[test]
    fn a_saved_pick_writes_both_keys_and_reads_back() {
        let p = std::env::temp_dir().join(format!("aspect_save_{}.cfg", std::process::id()));
        for a in [PresentAspect::Wide, PresentAspect::FourThree, PresentAspect::Melee, PresentAspect::Stretch] {
            let _ = std::fs::remove_file(&p);
            // an older file: widescreen=1 beside an a8 aspect
            std::fs::write(&p, "widescreen=1\naspect=73:60\n").unwrap();
            let mut s = melee_data::settings::Settings::with_env(&p, Box::new(|_| None));
            super::save_aspect(&mut s, a);
            let mut r = melee_data::settings::Settings::with_env(&p, Box::new(|_| None));
            assert_eq!(r.str_or("widescreen", ""), if a.wide() { "1" } else { "0" });
            let mut file = |k: &str| Some(r.str_or(k, "")).filter(|v| !v.is_empty());
            assert_eq!(resolve_aspect(&[], &mut file, &|_| None).unwrap(), a);
        }
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn flags_then_env_win() {
        use PresentAspect::*;
        // the flags first, over everything
        assert_eq!(entry(&["--widescreen"], Some("73:60"), Some("0"), Some("stretch"), Some("0")).unwrap(), Wide);
        assert_eq!(entry(&["--no-widescreen"], None, Some("1"), Some("73:60"), Some("1")).unwrap(), Melee);
        assert_eq!(entry(&["--no-widescreen"], None, None, Some("16:9"), None).unwrap(), FourThree);
        // MELEE_ASPECT is the entry
        assert_eq!(entry(&[], Some("4:3"), Some("1"), Some("16:9"), Some("1")).unwrap(), FourThree);
        assert_eq!(entry(&[], Some("stretch"), None, None, None).unwrap(), Stretch);
        assert_eq!(entry(&[], Some("16:9"), Some("0"), Some("73:60"), Some("0")).unwrap(), Wide);
        // MELEE_WIDESCREEN over the file: on is 16:9, off keeps the saved 4:3-frame shape
        assert_eq!(entry(&[], None, Some("1"), Some("73:60"), Some("0")).unwrap(), Wide);
        assert_eq!(entry(&[], None, Some("0"), Some("73:60"), Some("1")).unwrap(), Melee);
        assert_eq!(entry(&[], None, Some("0"), Some("16:9"), Some("1")).unwrap(), FourThree);
        assert_eq!(entry(&[], None, Some("0"), None, None).unwrap(), FourThree);
        // an unreadable MELEE_ASPECT is no override: the file's aspect stands
        assert_eq!(entry(&[], Some("junk"), None, Some("73:60"), None).unwrap(), Melee);
        assert_eq!(entry(&[], Some("junk"), None, Some("73:60"), Some("1")).unwrap(), Wide);
    }

    /// A start file's widescreen (the launcher's) counts where neither key is saved.
    #[test]
    fn saved_shapes_win_over_a_start_file() {
        let start = |k: &str| (k == "default_widescreen").then(|| "0".to_string());
        let e = |key: &str, v: &str| resolve_aspect(&[], &mut |k| (k == key).then(|| v.to_string()), &start).unwrap();
        assert_eq!(e("", ""), PresentAspect::FourThree);
        assert_eq!(e("widescreen", "1"), PresentAspect::Wide);
        assert_eq!(e("aspect", "16:9"), PresentAspect::Wide);
    }

    #[test]
    fn overlay_row_is_live_and_cycles_the_four_entries() {
        let mut o = crate::settings_overlay::Overlay::new(40);
        o.save = false;
        let (live, start, _) = o.row_state("aspect").expect("the VIDEO page has Aspect ratio");
        assert!(live);
        let mut seen = vec![start.clone()];
        for _ in 0..4 {
            assert!(o.step_row("aspect", 1));
            let c = o.take_changes();
            assert_eq!(c.len(), 1);
            assert!(c[0].live && c[0].key == "aspect");
            assert!(PresentAspect::parse(&c[0].value).is_some(), "{}", c[0].value);
            seen.push(c[0].value.clone());
        }
        // four steps go round: 16:9 -> 4:3 -> 73:60 -> stretch -> 16:9
        assert_eq!(seen[4], start);
        let mut names: Vec<_> = seen[..4].to_vec();
        names.sort();
        assert_eq!(names, vec!["16:9", "4:3", "73:60", "stretch"]);
        // no separate widescreen row contradicts it
        assert!(o.row_state("widescreen").is_none());
    }
}

static CURRENT: std::sync::OnceLock<Display> = std::sync::OnceLock::new();

/// The options [`setup`] resolved (the defaults before it ran).
pub fn current() -> Display {
    CURRENT.get().cloned().unwrap_or_else(|| Display::resolve(&[], &mut |_| None).unwrap())
}

/// The settings overlay's "Window size" in game: the window takes `v` (`WxH`, logical pixels as at start-up) at once,
/// unless it is fullscreen (the row is hidden there) or `v` is not a size. Presentation only: the resize reaches the
/// presenter and the renderer-side widescreen as a drag would (the camera-mode sim view stays the launch's). Returns
/// whether a resize was asked for (the OS may give a smaller window than a desktop can hold).
pub fn apply_window_size(window: &winit::window::Window, v: &str) -> bool {
    match parse_size(v) {
        Some((w, h)) if window.fullscreen().is_none() => {
            let _ = window.request_inner_size(winit::dpi::LogicalSize::new(w, h));
            true
        }
        _ => false,
    }
}

/// Resolve, apply and log the display options for `melee play` (and `--save-display`). Err: a bad value.
pub fn setup(args: &[String]) -> Result<Display, String> {
    let d = Display::from_args(args)?;
    for (k, v) in d.typed(args, Display::from_args(&[]).ok()) {
        std::env::set_var(format!("MELEE_{}", k.to_ascii_uppercase()), v);
    }
    d.apply();
    if let Some(v) = unreadable_aspect() {
        eprintln!("display: aspect '{}' is not 16:9 / 4:3 / 73:60 / stretch: ignored (now {})", v.trim(), d.aspect.name());
    }
    melee_gx::render::set_launch_aspect(d.aspect);
    let _ = CURRENT.set(d.clone());
    // `aspect` in the summary: the Aspect ratio entry (16:9 is widescreen; the others fit a 4:3 picture their way)
    eprintln!("play: display {}", d.summary());
    if args.iter().any(|a| a == "--save-display") {
        match d.save() {
            Ok(p) => eprintln!("play: display options saved to {}", p.display()),
            Err(e) => eprintln!("play: {e}"),
        }
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_and_precedence() {
        let none = |_: &str| None;
        let d = Display::resolve(&a(&[]), &mut { none }).unwrap();
        assert_eq!(d, Display { aspect: melee_gx::render::PresentAspect::Wide, widescreen: true, fullscreen: FullscreenMode::Off, window: (1280, 720), render_scale: None, msaa: 1, anisotropy: 16, vsync: true, camera_widescreen: false, fps_cap: 0, vrr: "auto".into(), interp: false, extrapolate: false, frame_latency: 2 });
        // an old saved "auto" reads as off
        assert!(!Display::resolve(&a(&["--interp", "auto"]), &mut { none }).unwrap().interp);
        let d = Display::resolve(&a(&["--fps-cap", "144", "--vrr", "on", "--interp", "on", "--interp-mode", "extrapolate", "--widescreen-mode", "camera", "--frame-latency", "1"]), &mut { none }).unwrap();
        assert!(d.fps_cap == 144 && d.vrr == "on" && d.interp && d.extrapolate && d.camera_widescreen && d.frame_latency == 1);
        assert!(Display::resolve(&a(&["--fps-cap", "5"]), &mut { none }).is_err());
        // the file / env says wide + exclusive + 4x; the flags win
        let mut file = |k: &str| match k {
            "widescreen" => Some("1".to_string()),
            "fullscreen" => Some("exclusive".to_string()),
            "msaa" => Some("4".to_string()),
            "render_scale" => Some("3".to_string()),
            _ => None,
        };
        let d = Display::resolve(&a(&[]), &mut file).unwrap();
        assert!(d.widescreen && d.fullscreen == FullscreenMode::Exclusive && d.msaa == 4 && d.render_scale == Some(3) && d.window == (1280, 720));
        let d = Display::resolve(&a(&["--no-widescreen", "--windowed", "--msaa", "2", "--render-scale", "auto", "--window", "800x600"]), &mut file).unwrap();
        assert!(!d.widescreen && d.fullscreen == FullscreenMode::Off && d.msaa == 2 && d.render_scale.is_none() && d.window == (800, 600));
        let d = Display::resolve(&a(&["--fullscreen"]), &mut { none }).unwrap();
        assert_eq!(d.fullscreen, FullscreenMode::Borderless);
        let d = Display::resolve(&a(&["--fullscreen=exclusive", "--vsync", "off"]), &mut { none }).unwrap();
        assert!(d.fullscreen == FullscreenMode::Exclusive && !d.vsync);
        assert!(Display::resolve(&a(&["--msaa", "3"]), &mut { none }).is_err());
        // anisotropy: the flag is strict, a bad saved value is the default
        assert_eq!(Display::resolve(&a(&["--anisotropy", "16x"]), &mut { none }).unwrap().anisotropy, 16);
        assert_eq!(Display::resolve(&a(&["--anisotropy", "off"]), &mut { none }).unwrap().anisotropy, 1);
        assert!(Display::resolve(&a(&["--anisotropy", "3"]), &mut { none }).is_err());
        assert_eq!(Display::resolve(&a(&[]), &mut |k: &str| (k == "anisotropy").then(|| "8".to_string())).unwrap().anisotropy, 8);
        assert_eq!(Display::resolve(&a(&[]), &mut |k: &str| (k == "anisotropy").then(|| "junk".to_string())).unwrap().anisotropy, 16);
        assert!(Display::resolve(&a(&["--window", "big"]), &mut { none }).is_err());
    }

    /// A flag that changes something is a launch option in the settings, one that changes nothing is not.
    #[test]
    fn flags_are_launch_options() {
        let resolve = |v: &[&str]| Display::resolve(&a(v), &mut |k: &str| (k == "fps_cap").then(|| "144".to_string())).unwrap();
        let typed = |v: &[&str]| resolve(v).typed(&a(v), Some(resolve(&[])));
        assert_eq!(typed(&["--interp", "on", "--vsync", "off", "--fps-cap", "144"]), [("vsync", "off".to_string()), ("interp", "on".to_string())]);
        assert_eq!(typed(&["--no-widescreen"]), [("widescreen", "0".to_string())]);
        assert_eq!(typed(&["--window", "800x600"]), [("window", "800x600".to_string())]);
    }

    #[test]
    fn rows_round_trip() {
        let d = Display { aspect: melee_gx::render::PresentAspect::Wide, widescreen: true, fullscreen: FullscreenMode::Borderless, window: (1600, 900), render_scale: Some(2), msaa: 4, anisotropy: 16, vsync: false, camera_widescreen: false, fps_cap: 240, vrr: "off".into(), interp: true, extrapolate: true, frame_latency: 1 };
        let rows = d.rows();
        let mut lk = |k: &str| rows.iter().find(|(r, _)| *r == k).map(|(_, v)| v.clone());
        assert_eq!(Display::resolve(&[], &mut lk).unwrap(), d);
        // a 4:3-frame entry round-trips too (widescreen=0 beside it)
        let d = Display { aspect: melee_gx::render::PresentAspect::Melee, widescreen: false, window: (1280, 960), ..d };
        let rows = d.rows();
        let mut lk = |k: &str| rows.iter().find(|(r, _)| *r == k).map(|(_, v)| v.clone());
        assert_eq!(Display::resolve(&[], &mut lk).unwrap(), d);
    }
}
