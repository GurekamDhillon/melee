//! `melee play` display options: widescreen, fullscreen, window size, render scale, MSAA, vsync.
//!
//! Each option is resolved as: the command-line flag, else the environment (`MELEE_<KEY>`), else `settings.cfg`
//! beside the executable (`MELEE_SETTINGS_CFG` moves it; the C build's key=value file, see cfg.rs), else the default.
//! `--save-display` writes the resolved values back to settings.cfg. The result is exported to the environment so
//! the layers below (melee_gx's renderer, melee_platform's presenter) read one answer.
//!
//! None of these reach the simulation: the headless engine (golden, gate) installs fixed view values of its own, and
//! the windowed view hooks (melee_engine view.rs) only shape cameras' projections and the render target, as the C
//! build's `gw_view_*` policy does. Notes: docs/rust-port/notes/display.md.
use melee_platform::FullscreenMode;

pub const HELP: &str = "\
display options (flag > MELEE_<KEY> env > settings.cfg key > default):
  --widescreen | --no-widescreen   16:9 (Hor+) in matches, the C build's gw_view policy; the menus and the CSS stay
                                   4:3 (pillarboxed). Key `widescreen` (0/1), default 0.
  --fullscreen[=borderless|exclusive] | --windowed
                                   start fullscreen; Alt+Enter toggles at any time. Key `fullscreen`
                                   (off|borderless|exclusive), default off. Exclusive uses the monitor's largest mode.
  --window WxH                     window client size, default 1280x960 (1280x720 with --widescreen). Key `window`
                                   (the overlay's Window size: windowed only, resizes at once).
  --render-scale N|auto            internal resolution, N x 480 lines (1..8); auto follows the window. Key
                                   `render_scale`, default auto.
  --msaa 1|2|4|8                   multisample anti-aliasing of the EFB pass (falls back to what the GPU supports).
                                   Key `msaa`, default 1 (off; auto render scale already supersamples small windows).
  --anisotropy 1|2|4|8|16          anisotropic filtering of the game's textures (presentation only; capped at what the
                                   GPU supports; off in low-spec mode). Key `anisotropy`, default 16 (exported to the
                                   renderer as MELEE_ANISO, which it replaces).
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
The content keeps its aspect: letterbox / pillarbox bars fill the rest of the window. Key `aspect` (env MELEE_ASPECT;
the settings overlay's Aspect ratio, live) shapes it: `4:3` (default) the frame as rendered, `73:60` a 4:3 frame at
Melee's authored camera shape (a widescreen frame keeps its own), `stretch` the whole window.";

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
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
    /// Resolve from `args` over `lookup` (a settings.cfg / env value by key; None when unset).
    pub fn resolve(args: &[String], lookup: &mut dyn FnMut(&str) -> Option<String>) -> Result<Self, String> {
        let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
        let has = |k: &str| args.iter().any(|a| a == k);
        let bad = |k: &str, v: &str| format!("display: bad {k} value '{v}' (see melee play --help)");
        let widescreen = if has("--widescreen") {
            true
        } else if has("--no-widescreen") {
            false
        } else {
            match lookup("widescreen") {
                Some(v) => parse_bool(&v).ok_or_else(|| bad("widescreen", &v))?,
                None => false,
            }
        };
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
        Ok(Display { widescreen, fullscreen, window, render_scale, msaa, anisotropy, vsync, camera_widescreen, fps_cap, vrr, interp, extrapolate, frame_latency })
    }

    /// Resolve against the real environment and settings.cfg.
    pub fn from_args(args: &[String]) -> Result<Self, String> {
        let mut s = crate::cfg::open();
        Self::resolve(args, &mut |k| {
            let v = s.str_or(k, "");
            (!v.trim().is_empty()).then_some(v)
        })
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

    /// Export to the environment the lower layers read, and to melee_engine's view state.
    pub fn apply(&self) {
        std::env::set_var("MELEE_WIDESCREEN", if self.widescreen { "1" } else { "0" });
        match self.render_scale {
            Some(n) => std::env::set_var("MELEE_RENDER_SCALE", n.to_string()),
            None => std::env::remove_var("MELEE_RENDER_SCALE"),
        }
        std::env::set_var("MELEE_MSAA", self.msaa.to_string());
        // the renderer's own name (not MELEE_ANISOTROPY, the settings key's override: the overlay would then read
        // every later change as overridden by the environment)
        std::env::set_var("MELEE_ANISO", self.anisotropy.to_string());
        std::env::set_var("MELEE_VSYNC", if self.vsync { "on" } else { "off" });
        std::env::set_var("MELEE_WIDESCREEN_MODE", if self.camera_widescreen { "camera" } else { "renderer" });
        std::env::set_var("MELEE_FPS_CAP", self.fps_cap.to_string());
        std::env::set_var("MELEE_VRR", &self.vrr);
        std::env::set_var("MELEE_INTERP", if self.interp { "1" } else { "0" });
        std::env::set_var("MELEE_INTERP_MODE", if self.extrapolate { "extrapolate" } else { "interpolate" });
        std::env::set_var("MELEE_FRAME_LATENCY", self.frame_latency.to_string());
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

/// settings.cfg `aspect` (`MELEE_ASPECT` wins; melee_gx `PresentAspect`): how the picture is fitted to the window. Not a
/// [`Display`] field: the overlay changes it live in the renderer, and nothing below the presenter reads it. A value
/// it cannot read is the default, as a settings file never stops the game.
pub fn aspect_setting() -> melee_gx::render::PresentAspect {
    aspect_from(crate::cfg::text("aspect"), false)
}

/// `warn`: log an unreadable value (once, at start-up; the overlay reads it again silently).
fn aspect_from(v: Option<String>, warn: bool) -> melee_gx::render::PresentAspect {
    let Some(v) = v else { return Default::default() };
    melee_gx::render::PresentAspect::parse(&v).unwrap_or_else(|| {
        if warn {
            eprintln!("display: aspect '{}' is not 4:3 / 73:60 / stretch: using 4:3", v.trim());
        }
        Default::default()
    })
}

#[cfg(test)]
mod aspect_tests {
    use super::aspect_from;
    use melee_gx::render::PresentAspect;

    #[test]
    fn saved_aspect_reads_and_falls_back() {
        assert_eq!(aspect_from(None, false), PresentAspect::FourThree);
        assert_eq!(aspect_from(Some("73:60".into()), false), PresentAspect::Melee);
        assert_eq!(aspect_from(Some("stretch".into()), false), PresentAspect::Stretch);
        assert_eq!(aspect_from(Some("16:10".into()), true), PresentAspect::FourThree);
    }

    #[test]
    fn overlay_row_is_live_and_cycles_the_three_shapes() {
        let mut o = crate::settings_overlay::Overlay::new(40);
        o.save = false;
        let (live, start, _) = o.row_state("aspect").expect("the VIDEO page has Aspect ratio");
        assert!(live);
        let mut seen = vec![start.clone()];
        for _ in 0..3 {
            assert!(o.step_row("aspect", 1));
            let c = o.take_changes();
            assert_eq!(c.len(), 1);
            assert!(c[0].live && c[0].key == "aspect");
            assert!(PresentAspect::parse(&c[0].value).is_some(), "{}", c[0].value);
            seen.push(c[0].value.clone());
        }
        // three steps go round: 4:3 -> 73:60 -> stretch -> 4:3
        assert_eq!(seen[3], start);
        let mut names: Vec<_> = seen[..3].to_vec();
        names.sort();
        assert_eq!(names, vec!["4:3", "73:60", "stretch"]);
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
    d.apply();
    let aspect = aspect_from(crate::cfg::text("aspect"), true);
    melee_gx::render::set_launch_aspect(aspect);
    let _ = CURRENT.set(d.clone());
    // `present_fit`: how a 4:3 picture is fitted into the window (settings `aspect`); a widescreen picture is drawn at the
    // window's own aspect whatever it says
    eprintln!("play: display {} present_fit={}", d.summary(), aspect.name());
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
        assert_eq!(d, Display { widescreen: false, fullscreen: FullscreenMode::Off, window: (1280, 960), render_scale: None, msaa: 1, anisotropy: 16, vsync: true, camera_widescreen: false, fps_cap: 0, vrr: "auto".into(), interp: false, extrapolate: false, frame_latency: 2 });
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

    #[test]
    fn rows_round_trip() {
        let d = Display { widescreen: true, fullscreen: FullscreenMode::Borderless, window: (1600, 900), render_scale: Some(2), msaa: 4, anisotropy: 16, vsync: false, camera_widescreen: false, fps_cap: 240, vrr: "off".into(), interp: true, extrapolate: true, frame_latency: 1 };
        let rows = d.rows();
        let mut lk = |k: &str| rows.iter().find(|(r, _)| *r == k).map(|(_, v)| v.clone());
        assert_eq!(Display::resolve(&[], &mut lk).unwrap(), d);
    }
}
