//! The settings, one model for three screens: the pages of the game's own menu (settings_page_host.rs), the launcher's
//! window (settings_window.rs) and the small list in game ([`LIST`]). F1, or Start while D-pad Down is held on any
//! controller, opens the pages from a menu made of plates and the list everywhere else ([`Opens`]).
//!
//! Pages: SESSION ("Return to main menu", "Quit game": the exits that work in every scene and mode, whatever owns
//! START; retail_flow / browser.rs `session_exit` runs them), LADDER, VIDEO (costume skins and pictures at its end),
//! AUDIO, OVERLAYS, GAME, CONTROLS (controls_page.rs: layouts, ports, rumble, the adapter; its own files), CHAT. Every
//! change is written to settings.cfg at once (`MELEE_SETTINGS_CFG` moves the file; a `MELEE_<KEY>` in the environment
//! still wins, and the row says so). Rows marked LIVE apply on the spot (volume, the practice overlays, the performance
//! HUD, skins offline); the others say "next launch". Every text is one the disc's font can draw, and short: a label has
//! 18 letters, a value 16, a help two lines of 35.
//!
//! Drawing: the gd-ui-v1 host renderer (melee_modhost `Batch` over the shared `Atlas`, melee_gx ui.rs): with UI mods
//! loaded the list is drawn into their batch (`PresHost::present_with`, after the mods, layer MODAL), else into the
//! batch it shares with the set-flow layer (`setflow::Shared`, built once at boot: opening it never builds the atlas's
//! faces); either way one instanced draw per present, and nothing at all while closed.
//!
//! Sim safety: the overlay is harness-owned (a field of `RetailPlay`, never a static, never in the arena). Its only
//! path into the game is the input boundary: while open it zeroes the owning port's pad (as an exclusive gd-ui
//! capture does), before the recorder and the rollback submit, so a replay or a netplay peer sees exactly what this
//! side played. It never masks a replay feed. None of its settings reach the simulation (cosmetics.rs's rule for
//! skins), but the GAME page's offline rules (the rows whose help starts "Offline"): `play` reads them at launch, for a
//! plain offline run only (play.rs `offline_rules_allowed`), and they hold for the whole run; netplay never sees them,
//! and a recording (.mrpl meta, .slp gameplayCodes) carries them to its playback.
//!
//! Reference (behaviour only, reimplemented): Hero's melee-unlocked PC settings overlay (`pc_settings.cpp`: F1 /
//! Start + D-pad Down, category pages, restart notices).
use melee_gx::ui::Atlas;
use melee_modhost::ui::cmd::{self as cmd, Batch, Pen};
use melee_modhost::ui::theme;
use melee_modes::tu::mnrows::Line;
use melee_modes::tu::nucleus_page::fit;
use melee_platform::pad::*;
use melee_types::PADStatus;

// gd-ui-v1 text roles (cmd::ROLES): label, value, body, big
const ROLE_VALUE: i32 = 1;
const ROLE_BODY: i32 = 2;
const ROLE_BIG: i32 = 3;

#[derive(Clone, Debug)]
enum Kind {
    Toggle,
    /// (shown, stored) choices
    Choice(Vec<(String, String)>),
    Slider { lo: i32, hi: i32, step: i32 },
    /// Voice chat's signal meter (display only; drawn from the microphone's level, with the open mic threshold).
    Meter,
    /// A command (SESSION page): A runs it (a live change `action:<key>`), the overlay closes.
    Action,
    /// A value shown, never changed (the adapter's polling rate; set from outside).
    Readout(String),
    /// A section title between rows: never selected.
    Header,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub key: String,
    label: String,
    kind: Kind,
    /// Toggle: 0/1; Choice: index; Slider: value.
    pub value: i32,
    live: bool,
    help: String,
    /// Set from outside (a skin's verdict).
    pub note: String,
}

impl Row {
    /// A section title (CONTROLS: PORTS, GC ADAPTER, LAYOUT).
    pub fn header(label: &str) -> Row {
        Row { key: String::new(), label: label.into(), kind: Kind::Header, value: 0, live: true, help: String::new(), note: String::new() }
    }
    /// A live choice of (shown, stored) values, `value` the index.
    pub fn choice_row(key: &str, label: &str, opts: Vec<(String, String)>, value: i32, help: &str) -> Row {
        Row { key: key.into(), label: label.into(), kind: Kind::Choice(opts), value, live: true, help: help.into(), note: String::new() }
    }
    /// A value shown and never changed.
    pub fn readout(key: &str, label: &str, text: &str, help: &str) -> Row {
        Row { key: key.into(), label: label.into(), kind: Kind::Readout(text.into()), value: 0, live: true, help: help.into(), note: String::new() }
    }
    /// A command row (`action:<key>`).
    pub fn action(key: &str, label: &str, help: &str) -> Row {
        Row { key: key.into(), label: label.into(), kind: Kind::Action, value: 0, live: true, help: help.into(), note: String::new() }
    }
    /// A live on/off row (`dflt` when settings.cfg has no value; `off` / `0` read as off).
    pub fn toggle_row(key: &str, label: &str, dflt: bool, help: &str) -> Row {
        toggle(key, label, dflt, true, help)
    }
    fn shown(&self) -> String {
        match &self.kind {
            Kind::Toggle => if self.value != 0 { "On" } else { "Off" }.into(),
            Kind::Choice(c) => c.get(self.value as usize).map_or(String::new(), |c| c.0.clone()),
            Kind::Slider { .. } if PERCENT_ROWS.contains(&self.key.as_str()) => format!("{}%", self.value),
            Kind::Slider { .. } => format!("{}", self.value),
            Kind::Readout(t) => t.clone(),
            Kind::Action | Kind::Meter | Kind::Header => String::new(),
        }
    }
    /// The settings.cfg value.
    pub fn stored(&self) -> String {
        match &self.kind {
            Kind::Toggle => (self.value != 0 as i32).then_some("1").unwrap_or("0").into(),
            Kind::Choice(c) => c.get(self.value as usize).map_or(String::new(), |c| c.1.clone()),
            Kind::Slider { .. } => self.value.to_string(),
            Kind::Action | Kind::Meter | Kind::Readout(_) | Kind::Header => String::new(),
        }
    }
    fn step(&mut self, d: i32) -> bool {
        let old = self.value;
        match &self.kind {
            Kind::Toggle => self.value = (self.value == 0) as i32,
            Kind::Choice(c) => {
                let n = c.len() as i32;
                if n > 0 {
                    self.value = (self.value + d).rem_euclid(n);
                }
            }
            Kind::Slider { lo, hi, step } => self.value = (self.value + d * step).clamp(*lo, *hi),
            Kind::Action | Kind::Meter | Kind::Readout(_) | Kind::Header => {}
        }
        self.value != old
    }
}

pub struct Page {
    name: &'static str,
    pub rows: Vec<Row>,
}

/// A change the caller applies (live ones) after the overlay saved it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub key: String,
    pub value: String,
    pub live: bool,
}

/// What F1 and the pad combo do. The caller sets it before each `input`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Opens {
    #[default]
    List,
    /// The pages of the game's menu: open them, or go back from them.
    Page,
}

/// The small list in game: the rows whose keys start so, a mute row per player in voice chat among them.
const LIST: [&str; 11] = ["volume", "music", "sfx", "overlay", "input_display", "lcancel_indicator", "no_screen_shake", "voice_muted", VOICE_MUTE_PLAYER, "menu", "quit"];

/// What a row and a change say when `MELEE_<KEY>` or the command line decides.
const BY_LAUNCH: &str = "A launch option sets this one.";

/// Ticks (two seconds) a stick or trigger held over a close stays from the game at most (Overlay::release).
pub const GUARD_TICKS: u32 = 120;

/// Ticks (half a second) in which a pad that just (re)connected gives the overlay no presses.
pub const RECONNECT_SETTLE: u8 = 30;

pub struct Overlay {
    pub open: bool,
    pub opens: Opens,
    /// A page of the game's menu shows its rows ([`Overlay::show`]). It is `open` as well while a view or a press-to-bind
    /// started there runs, with the pad that started it as its owner.
    menu: bool,
    /// The row used last on such a page: a notice stands there.
    used: String,
    /// The device row was built while the device prefetch was running (filled at the first look).
    devices_pending: bool,
    pub pages: Vec<Page>,
    page: usize,
    row: usize,
    /// The port that opened it (its pad is masked while open); None: opened from the keyboard.
    owner: Option<usize>,
    prev: [u16; 4],
    /// Per port: the pad was connected on the last tick (`err == PAD_ERR_NONE`).
    was_connected: [bool; 4],
    /// Per port: ticks left in which a pad that just (re)connected gives no presses (`RECONNECT_SETTLE`).
    settle: [u8; 4],
    held: u32,
    stick_prev: i8,
    f1_prev: bool,
    /// Per port: buttons still held from a close (B / Start): kept from the game until released, so the close never
    /// becomes a press on the screen underneath.
    swallow: [u16; 4],
    /// Changes since the last `take_changes`.
    changes: Vec<Change>,
    /// Write settings.cfg (off in the unit tests).
    pub save: bool,
    notice: Option<(String, u32)>,
    /// Drawn into the last shared frame (no UI mods: `setflow::Shared`, the batch and atlas built once at boot); the
    /// window shot then takes the window as shown.
    pub shown: bool,
    /// Quads of the last drawn frame (log / tests).
    pub last_quads: usize,
    /// The launcher's settings window (settings_window.rs): the panel centred in its own window.
    pub window_mode: bool,
    /// A one-line strip drawn while the overlay is closed (the ladder's status on menu scenes; ladder_client.rs).
    /// The caller clears it during matches.
    pub ticker: Option<String>,
    /// The ticker goes to the bottom right (a select screen: its BACK banner holds the top right).
    pub ticker_low: bool,
    /// Voice chat's notice while the overlay is closed, bottom left ("Voice chat muted (F5)"; voice_host.rs). Empty: none.
    pub voice_notice: &'static str,
    /// The CONTROLS page's state (controls_page.rs).
    pub controls: crate::controls_page::State,
    /// A press-to-bind on a CONTROLS row: the row's key and the ticks left before it gives up.
    listen: Option<(String, u32)>,
    /// The last press-to-bind the overlay ended was cancelled by Escape (not the time out): a remap pass stops.
    pub listen_escaped: bool,
    /// What the last `input` took from each port (melee_platform::pad_read::UiMask values: MASK_FULL or the swallowed
    /// buttons): the caller hands it to the early-input sampler and the offline input delay's queue, which hold input
    /// read before this mask (retail_flow.rs).
    pub masked: [u32; 4],
    /// Per port: ticks left in which a port let go by a close keeps its sticks and triggers from the game until they are
    /// back at rest (0: none).
    guard: [u32; 4],
    /// Per port: the stick was past half last tick (a keyboard-opened menu's owner is a pad that pushes it now).
    pushed: [bool; 4],
    /// The CONTROLS page's masked device port of the last input (its release swallows like a close).
    last_mask_port: Option<usize>,
}

fn cfg_val(key: &str) -> Option<String> {
    crate::cfg::text(key)
}

/// A live 0..100 slider (step 5) from settings.cfg.
fn slider(key: &str, label: &str, dflt: i32, help: &str) -> Row {
    let value = cfg_val(key).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(dflt).clamp(0, 100);
    Row { key: key.into(), label: label.into(), kind: Kind::Slider { lo: 0, hi: 100, step: 5 }, value, live: true, help: help.into(), note: String::new() }
}

/// Hero's "Output device": the system default or one device by name (`audio_device`); applies on the next launch.
fn device_row(devices: &[String]) -> Row {
    let cur = crate::audio::output_device().unwrap_or_default();
    let mut c: Vec<(String, String)> = vec![("System default".into(), String::new())];
    c.extend(devices.iter().map(|d| (d.clone(), d.clone())));
    if !cur.is_empty() && !devices.contains(&cur) {
        c.push((format!("{cur} (not connected)"), cur.clone()));
    }
    let value = c.iter().position(|o| o.1 == cur).unwrap_or(0) as i32;
    Row { key: "audio_device".into(), label: "Output device".into(), kind: Kind::Choice(c), value, live: false, help: "The speakers or headphones the game plays on.".into(), note: String::new() }
}

/// "Audio mode" and "Audio buffer" (settings.cfg `audio_mode` / `audio_buffer_ms`; `MELEE_AUDIO_MODE` /
/// `MELEE_AUDIO_BUFFER_MS` win, melee_audio `DriverConfig::from_lookup`): read when the device opens, so both apply on
/// the next launch. Auto is the port's default (the device's own buffer, a 60 ms adaptive cushion); Low latency a
/// 10 ms cushion and a 5 ms device buffer. The buffer is the device buffer asked for (0..100 ms; Auto: the mode's own).
/// A saved buffer that is not listed shows as itself.
fn audio_mode_row() -> Row {
    choice("audio_mode", "Audio mode", &[("Auto", "auto"), ("Low latency", "low")], "auto", false, "Low latency: less delay, may crackle.")
}

fn audio_buffer_row() -> Row {
    let opts = [("Auto", "auto"), ("5 ms", "5"), ("10 ms", "10"), ("20 ms", "20"), ("30 ms", "30"), ("40 ms", "40"), ("60 ms", "60"), ("80 ms", "80"), ("100 ms", "100")];
    let mut buf = choice("audio_buffer_ms", "Audio buffer", &opts, "auto", false, "The device buffer. Auto suits the mode.");
    // read as the driver does (C atoi, clamped 0..100): only `auto` or empty is Auto
    let saved = cfg_val("audio_buffer_ms").filter(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("auto"));
    if let (Some(n), Kind::Choice(c)) = (saved.map(|v| buffer_ms_like_driver(&v)), &mut buf.kind) {
        let v = n.to_string();
        if !c.iter().any(|o| o.1 == v) {
            c.push((if n == 0 { "Device default".into() } else { format!("{n} ms") }, v.clone()));
        }
        buf.value = c.iter().position(|o| o.1 == v).unwrap_or(0) as i32;
    }
    buf
}

/// melee_audio output.rs's reading of `MELEE_AUDIO_BUFFER_MS`: C `atoi` (leading blanks, a sign, the leading digits;
/// 0 when none), clamped to 0..100.
fn buffer_ms_like_driver(v: &str) -> u32 {
    let t = v.trim_start();
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let n: i64 = t.bytes().take_while(u8::is_ascii_digit).take(9).fold(0, |a, d| a * 10 + (d - b'0') as i64);
    if neg { 0 } else { n.min(100) as u32 }
}

#[cfg(test)]
mod audio_rows_tests {
    use super::*;

    #[test]
    fn audio_mode_and_buffer_rows_wait_for_the_next_launch() {
        let mut o = Overlay::new(40);
        o.save = false;
        assert!(o.select_page("AUDIO"));
        let keys: Vec<_> = o.rows().iter().map(|r| r.key.clone()).collect();
        let dev = keys.iter().position(|k| k == "audio_device").unwrap();
        assert_eq!(&keys[dev + 1..dev + 3], &["audio_mode".to_string(), "audio_buffer_ms".to_string()]);
        for key in ["audio_mode", "audio_buffer_ms"] {
            let (live, _, _) = o.row_state(key).unwrap();
            assert!(!live, "{key}");
            assert!(o.step_row(key, 1));
            let c = o.take_changes();
            assert_eq!(c.len(), 1);
            assert!(!c[0].live && c[0].key == key, "{c:?}");
        }
        assert_eq!(buffer_ms_like_driver("20ms"), 20);
        assert_eq!(buffer_ms_like_driver(" 500"), 100);
        assert_eq!(buffer_ms_like_driver("abc"), 0);
        assert_eq!(buffer_ms_like_driver("-5"), 0);
        // the stored values are what melee_audio reads
        let r = audio_mode_row();
        if let Kind::Choice(c) = &r.kind {
            assert_eq!(c.iter().map(|o| o.1.as_str()).collect::<Vec<_>>(), ["auto", "low"]);
        }
        let r = audio_buffer_row();
        if let Kind::Choice(c) = &r.kind {
            assert_eq!(c[0].1, "auto");
            assert!(c[1..].iter().all(|o| o.1.parse::<u32>().is_ok_and(|n| (1..=100).contains(&n))));
        }
    }
}

fn choice(key: &str, label: &str, opts: &[(&str, &str)], dflt: &str, live: bool, help: &str) -> Row {
    let cur = cfg_val(key).unwrap_or_else(|| dflt.to_string()).to_ascii_lowercase();
    let c: Vec<(String, String)> = opts.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let value = c.iter().position(|o| o.1 == cur).unwrap_or(0) as i32;
    Row { key: key.into(), label: label.into(), kind: Kind::Choice(c), value, live, help: help.into(), note: String::new() }
}

/// MSAA: only the counts the renderer's device supports for every EFB attachment format (all four before a renderer
/// exists); a saved count it lacks shows as the one the renderer clamped it to.
fn msaa_row() -> Row {
    let all = [("Off", "1"), ("2x", "2"), ("4x", "4"), ("8x", "8")];
    let mask = melee_gx::render::SUPPORTED_MSAA.load(std::sync::atomic::Ordering::Relaxed);
    let opts: Vec<(&str, &str)> = all.iter().copied().filter(|(_, v)| mask == 0 || mask >> v.parse::<u32>().unwrap() & 1 != 0).collect();
    let mut r = choice("msaa", "Anti-aliasing", &opts, "1", false, "Smooths the edges of fighters and stages.");
    if mask != 0 {
        let want = cfg_val("msaa").and_then(|v| v.trim().trim_end_matches(['x', 'X']).parse::<u32>().ok()).unwrap_or(1);
        let got = melee_gx::render::clamp_msaa(want, mask).to_string();
        if let Kind::Choice(c) = &r.kind {
            r.value = c.iter().position(|o| o.1 == got).unwrap_or(0) as i32;
        }
    }
    r
}

/// Anisotropic filtering (live: the renderer rebuilds its samplers): the levels up to the device's (all five before a
/// renderer exists; only Off in low-spec mode, where the renderer forces it off). Default 16x (Melee Unlocked's).
fn aniso_row() -> Row {
    let all = [("Off", "1"), ("2x", "2"), ("4x", "4"), ("8x", "8"), ("16x", "16")];
    let max = melee_gx::render::SUPPORTED_ANISO.load(std::sync::atomic::Ordering::Relaxed);
    let opts: Vec<(&str, &str)> = all.iter().copied().filter(|(_, v)| max == 0 || v.parse::<u32>().unwrap() <= max).collect();
    let lowspec = max == 1 && melee_gx::render::LOWSPEC.load(std::sync::atomic::Ordering::Relaxed);
    let help = if lowspec { "Off in low-spec mode." } else { "Sharper floors and walls at an angle." };
    let mut r = choice("anisotropy", "Texture filtering", &opts, "16", true, help);
    // a saved level the device lacks shows as the one the renderer clamped it to
    let want = cfg_val("anisotropy").and_then(|v| crate::display::parse_aniso(&v)).unwrap_or(16);
    let got = melee_gx::render::clamp_aniso(want, if max == 0 { 16 } else { max }).to_string();
    if let Kind::Choice(c) = &r.kind {
        r.value = c.iter().position(|o| o.1 == got).unwrap_or(0) as i32;
    }
    r
}

/// The VIDEO page's quality preset row (Melee Unlocked's "Quality"): derived from the rows it sets, never saved itself.
pub const QUALITY: &str = "video_quality";

/// (shown, render_scale, msaa, anisotropy) per preset. Medium is the defaults (a fresh settings.cfg shows it); Low is
/// the cheapest image (MU's Low / low-spec: native lines, no AA, no filtering); High adds 4x MSAA. The render scale's
/// Auto already follows the window. Any other combination shows as Custom. On purpose not MU's table (Medium 2x / 4x
/// filtering, High auto / 16x; its default is High and its AA is supersampling, ours MSAA): our Medium is the
/// defaults (MU's High image without AA), and High is that plus MSAA. The first-run setup window's Quality
/// (setup_window.rs) is a separate, older choice.
/// Low-spec mode: the filtering row offers only Off (the renderer forces it), so every preset's filtering resolves to
/// Off ([`preset_option`]); the row shows the preset whose scale and MSAA match, and a pick never overwrites the saved
/// filtering level (that row does not change), which comes back once low-spec mode is off.
const QUALITY_PRESETS: [(&str, &str, &str, &str); 3] = [("Low", "1", "1", "1"), ("Medium", "auto", "1", "16"), ("High", "auto", "4", "16")];

fn quality_row() -> Row {
    let mut c: Vec<(String, String)> = QUALITY_PRESETS.iter().map(|p| (p.0.to_string(), p.0.to_ascii_lowercase())).collect();
    c.push(("Custom".into(), "custom".into()));
    Row { key: QUALITY.into(), label: "Quality".into(), kind: Kind::Choice(c), value: 3, live: true, help: "Resolution, anti-aliasing and filtering at once.".into(), note: String::new() }
}

/// The option of `r` a preset's `want` lands on: the same stored value, else (a device without that MSAA / filtering
/// level) the largest numeric option below it, as the renderer would clamp it.
fn preset_option(r: &Row, want: &str) -> Option<i32> {
    let Kind::Choice(c) = &r.kind else { return None };
    if let Some(i) = c.iter().position(|o| o.1 == want) {
        return Some(i as i32);
    }
    let w: u32 = want.parse().ok()?;
    c.iter().enumerate().filter_map(|(i, o)| o.1.parse::<u32>().ok().filter(|&n| n <= w).map(|n| (n, i as i32))).max().map(|x| x.1)
}

/// Set the Quality row among `rows` (one page's) to the preset its render scale / MSAA / filtering rows match.
fn sync_quality_rows(rows: &mut [Row]) {
    let get = |k: &str| rows.iter().find(|r| r.key == k);
    let (Some(scale), Some(msaa), Some(aniso)) = (get("render_scale"), get("msaa"), get("anisotropy")) else { return };
    let matches = |p: &(&str, &str, &str, &str)| [(scale, p.1), (msaa, p.2), (aniso, p.3)].iter().all(|(r, want)| preset_option(r, want) == Some(r.value));
    let i = QUALITY_PRESETS.iter().position(matches).unwrap_or(QUALITY_PRESETS.len()) as i32;
    if let Some(q) = rows.iter_mut().find(|r| r.key == QUALITY) {
        q.value = i;
    }
}

impl Overlay {
    /// Voice chat's per-player mute rows ("Mute P2"), at the end of the AUDIO page while a voice session runs (Hero's
    /// "Players in this match"); `talking` marks who is heard now. Each tick while open.
    pub fn sync_voice_players(&mut self) {
        let (session, me) = (melee_voice::session_active(), melee_voice::local_player());
        self.voice_players(&Vec::from_iter((0..melee_voice::PLAYERS).filter(|&p| session && p as i32 != me && melee_voice::player_present(p))));
        for (key, on) in [(VOICE_TEST, melee_voice::monitor()), ("voice_muted", melee_voice::settings().muted)] {
            self.set_value(key, on);
        }
    }

    /// A mute row for each of `want`. The cursor stays on its row; if that went, it goes to the first one: an A meant for
    /// that player must not mute everyone.
    fn voice_players(&mut self, want: &[usize]) {
        let Some(pi) = self.pages.iter().position(|p| p.name == "AUDIO") else { return };
        let at = self.rows().get(self.row).map(|r| r.key.clone());
        let rows = &mut self.pages[pi].rows;
        rows.retain(|r| !r.key.starts_with(VOICE_MUTE_PLAYER) || want.iter().any(|p| r.key == format!("{VOICE_MUTE_PLAYER}{p}")));
        for &p in want {
            let key = format!("{VOICE_MUTE_PLAYER}{p}");
            let label = format!("Mute P{}{}", p + 1, if melee_voice::talking(p) { "  talking" } else { "" });
            match rows.iter_mut().find(|r| r.key == key) {
                Some(r) => r.label = label,
                None => rows.push(Row { key, label, kind: Kind::Toggle, value: melee_voice::player_muted(p) as i32, live: true, help: "Players in this match: stop hearing this one.".into(), note: String::new() }),
            }
        }
        if self.page == pi && !at.is_some_and(|k| self.select_row(&k)) {
            self.select_row("volume");
        }
    }

    /// Rebuild the device-dependent rows (MSAA, texture filtering) once the renderer knows what the device supports
    /// (the overlay may be built first).
    pub fn refresh_msaa(&mut self) {
        for r in [msaa_row(), aniso_row()] {
            if let Some(x) = self.pages.iter_mut().flat_map(|p| p.rows.iter_mut()).find(|x| x.key == r.key) {
                *x = r;
            }
        }
        self.sync_quality();
    }
}

/// "Open melee links" (melee://): the OS registration itself is the state (links.rs `registered`), not settings.cfg; a change
/// runs `--register-links` / `--unregister-links`'s code (the caller applies the live change `link_handler`).
fn link_handler_row() -> Row {
    let on = crate::links::registered();
    Row { key: LINK_HANDLER.into(), label: "Open melee links".into(), kind: Kind::Toggle, value: on as i32, live: true, help: "A melee link on a web page opens in this game.".into(), note: String::new() }
}

/// "Aspect ratio" (settings.cfg `aspect` and `widescreen`, display.rs `resolve_aspect`; live: the renderer widens and
/// refits from the next present). 16:9 (the default) is the renderer's widescreen: Hor+ matches as wide as the window,
/// no bars, not stretched (the old "Widescreen 16:9" row, which this entry replaces). Then Dolphin's shapes for a 4:3
/// frame: 4:3 as rendered, Melee's own 73:60, or stretched. A saved value in another spelling (`melee`, `wide`) shows as
/// the entry it means. With the camera widescreen mode (fixed for the run) 16:9 on / off waits for the next launch.
fn aspect_row() -> Row {
    // DRAFT strings (owner approved "Aspect ratio", "4:3", "73:60", "Stretch"): "16:9" and the help line
    let mut r = choice("aspect", "Aspect ratio", &[("16:9", "16:9"), ("4:3", "4:3"), ("73:60", "73:60"), ("Stretch", "stretch")], "16:9", true, "16:9 fills a wide window. 73:60 is Melee's true shape.");
    let now = crate::display::aspect_setting().name();
    if let Kind::Choice(c) = &r.kind {
        r.value = c.iter().position(|o| o.1 == now).unwrap_or(0) as i32;
    }
    r
}

/// The settings row key of "Open melee links" (never written to settings.cfg).
pub const LINK_HANDLER: &str = "link_handler";
/// The LADDER page's rows: the account (an action: retail_flow.rs sends it to ladder_client.rs as
/// `action:ladder_account`) and the status (its sub-line). Queueing is the online menu's ladder row (ladder_ranked.rs).
pub const LADDER_ACCOUNT: &str = "ladder_account";
pub const LADDER_STATUS: &str = "ladder_status";
/// The LADDER page's "Save my replays" (settings.cfg `save_my_replays`, default On): the account's setting on melee.rs
/// (`POST /ladder/api/me/save-replays`), sent by ladder_client.rs when it changes while signed in. One setting for one
/// use (owner, Dec 11): the replay collection only, nothing else.
pub const SAVE_MY_REPLAYS: &str = "save_my_replays";

/// "Window size" (settings.cfg `window`, display.rs: `--window` > `MELEE_WINDOW` > the key > 1280x960, 1280x720 with
/// widescreen): Melee Unlocked's presets (pc_settings.cpp), 4:3 first, then 16:9. Shown in windowed mode only; in game
/// the window takes the size at once (retail_flow.rs), and it is the size the next launch opens at.
pub const WINDOW_PRESETS: [(u32, u32); 9] = [(640, 480), (960, 720), (1280, 960), (1440, 1080), (1600, 1200), (1920, 1440), (1280, 720), (1920, 1080), (2560, 1440)];

/// The presets as (shown, stored) choices, and the index of `now` (a size that is not a preset is added as "Custom").
pub fn window_choices(now: (u32, u32)) -> (Vec<(String, String)>, i32) {
    let mut c: Vec<(String, String)> = WINDOW_PRESETS.iter().map(|&(w, h)| (format!("{w}x{h} ({})", if w * 3 == h * 4 { "4:3" } else { "16:9" }), format!("{w}x{h}"))).collect();
    let at = match WINDOW_PRESETS.iter().position(|&p| p == now) {
        Some(i) => i,
        None => {
            c.push((format!("Custom ({}x{})", now.0, now.1), format!("{}x{}", now.0, now.1)));
            c.len() - 1
        }
    };
    (c, at as i32)
}

/// The window size the row starts at: `--window` or `MELEE_WINDOW`, else the saved one, else the default (which a bad
/// saved value shows too).
fn window_row() -> Row {
    let saved = |k: &str| matches!(k, "window" | "widescreen" | "aspect").then(|| crate::cfg::text(k)).flatten();
    let now = crate::display::Display::resolve(&[], &mut { saved }).map_or((1280, 960), |d| d.window);
    let (c, value) = window_choices(now);
    Row::choice_row("window", "Window size", c, value, "Windowed only. Resizes the game window.")
}

impl Overlay {
    /// Show "Window size" in windowed mode only: in fullscreen it is taken off the VIDEO page (after "Fullscreen"),
    /// and put back when the window is a window again. Called while the overlay is open (retail_flow.rs) and when the
    /// settings window's Fullscreen row changes.
    pub fn show_window_row(&mut self, windowed: bool) {
        let Some(pi) = self.pages.iter().position(|p| p.name == "VIDEO") else { return };
        let at = self.pages[pi].rows.iter().position(|r| r.key == "window");
        match (windowed, at) {
            (true, None) => {
                let i = self.pages[pi].rows.iter().position(|r| r.key == "fullscreen").map_or(0, |i| i + 1);
                self.pages[pi].rows.insert(i, window_row());
                if self.page == pi && self.row >= i {
                    self.row += 1;
                }
            }
            (false, Some(i)) => {
                self.pages[pi].rows.remove(i);
                if self.page == pi && self.row > i {
                    self.row -= 1;
                }
                let n = self.pages[pi].rows.len();
                if self.page == pi && self.row >= n {
                    self.row = n.saturating_sub(1);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod window_row_tests {
    use super::*;

    #[test]
    fn presets_and_custom() {
        let (c, i) = window_choices((1280, 960));
        assert_eq!(c.len(), WINDOW_PRESETS.len());
        assert_eq!(c[i as usize], ("1280x960 (4:3)".to_string(), "1280x960".to_string()));
        assert_eq!(c[7].0, "1920x1080 (16:9)");
        let (c, i) = window_choices((950, 577));
        assert_eq!(c.len(), WINDOW_PRESETS.len() + 1);
        assert_eq!(c[i as usize], ("Custom (950x577)".to_string(), "950x577".to_string()));
    }

    #[test]
    fn row_follows_windowed_mode_and_keeps_the_selection() {
        let mut o = Overlay::new(40);
        o.save = false;
        assert!(o.select_page("VIDEO"));
        let keys = |o: &Overlay| o.rows().iter().map(|r| r.key.clone()).collect::<Vec<_>>();
        let k = keys(&o);
        let fs = k.iter().position(|x| x == "fullscreen").unwrap();
        assert_eq!(k[fs + 1], "window", "after Fullscreen");
        // the cursor on VSync (below the row): it stays on VSync as the row goes and comes back
        o.row = k.iter().position(|x| x == "vsync").unwrap();
        o.show_window_row(false);
        assert!(!keys(&o).contains(&"window".to_string()));
        assert_eq!(o.rows()[o.row].key, "vsync");
        o.show_window_row(false); // twice: nothing more
        assert_eq!(o.rows()[o.row].key, "vsync");
        o.show_window_row(true);
        assert_eq!(keys(&o), k);
        assert_eq!(o.rows()[o.row].key, "vsync");
        o.show_window_row(true);
        assert_eq!(keys(&o), k);
        // the cursor on the row itself when it goes: the next row, never past the end
        o.row = fs + 1;
        o.show_window_row(false);
        assert!(o.row < o.rows().len());
        // a change is live, stored as WxH
        o.show_window_row(true);
        assert!(o.step_row("window", 1));
        let c = o.take_changes();
        assert_eq!(c.len(), 1);
        assert!(c[0].live && c[0].key == "window" && c[0].value.split_once('x').is_some(), "{c:?}");
    }
}

/// Sliders shown as a percentage.
const PERCENT_ROWS: &[&str] = &["volume", "music", "sfx", "voice_gain", "voice_volume"];

/// Voice chat's rows (Hero's Settings, Audio, Voice chat; his words). All live: voice_host.rs applies them, and who
/// may talk changes from the next match (the link announces it).
fn voice_rows() -> Vec<Row> {
    crate::voice_host::init();
    let sl = |key: &str, label: &str, lo: i32, hi: i32, step: i32, dflt: i32, help: &str| {
        let value = cfg_val(key).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(dflt).clamp(lo, hi);
        Row { key: key.into(), label: label.into(), kind: Kind::Slider { lo, hi, step }, value, live: true, help: help.into(), note: String::new() }
    };
    let keys = |key: &str, label: &str, names: &[&str], dflt: &str, help: &str| {
        let opts: Vec<(String, String)> = names.iter().map(|n| (crate::voice_host::key_label(crate::voice_host::key_named(n)), n.to_string())).collect();
        let cur = cfg_val(key).unwrap_or_else(|| dflt.to_string());
        let value = opts.iter().position(|o| o.1.eq_ignore_ascii_case(&cur)).unwrap_or(0) as i32;
        Row { key: key.into(), label: label.into(), kind: Kind::Choice(opts), value, live: true, help: help.into(), note: String::new() }
    };
    let mics = melee_voice::capture::list_microphones();
    let cur = cfg_val("voice_device").unwrap_or_default();
    let mut mic: Vec<(String, String)> = vec![("System default".into(), String::new())];
    mic.extend(mics.iter().map(|d| (d.clone(), d.clone())));
    if !cur.is_empty() && !mics.contains(&cur) {
        mic.push((format!("{cur} (not connected)"), cur.clone()));
    }
    let mic_value = mic.iter().position(|o| o.1 == cur).unwrap_or(0) as i32;
    vec![
        toggle("voice_enabled", "Voice chat", false, true, "YouGame matches only, never Slippi. Next match."),
        toggle("voice_muted", "Mute voice chat", false, true, "Nobody is heard, and your microphone is not sent."),
        keys("voice_mute_key", "Mute key", &["None", "F2", "F3", "F4", "F5", "KeyM"], "F5", "Flips the mute in game."),
        Row { key: "voice_device".into(), label: "Microphone".into(), kind: Kind::Choice(mic), value: mic_value, live: true, help: "The capture device.".into(), note: String::new() },
        choice("voice_mode", "Voice mode", &[("Push to talk", "0"), ("Open mic", "1")], "0", true, "Push to talk, or Open mic over the threshold."),
        toggle("voice_dpad_down", "Talk on D-pad Down", true, true, "Hold D-pad Down to talk, in menus and matches."),
        keys("voice_key", "Push to talk key", &["None", "KeyV", "KeyB", "KeyT", "KeyG", "CapsLock", "AltLeft"], "None", "A key that talks too, while the game has focus."),
        Row { key: VOICE_METER.into(), label: "Signal".into(), kind: Kind::Meter, value: 0, live: true, help: "After gain. Open mic sends it over the threshold.".into(), note: String::new() },
        sl("voice_gain", "Microphone gain", 0, 400, 10, 100, "Speak normally: Signal should reach about 50."),
        sl("voice_threshold", "Open mic threshold", 0, 100, 1, 35, "Sent while over it, and a quarter second after."),
        Row { key: VOICE_TEST.into(), label: "Test microphone".into(), kind: Kind::Toggle, value: melee_voice::monitor() as i32, live: true, help: "Hear yourself as the others do. Use headphones.".into(), note: String::new() },
        sl("voice_volume", "Voices volume", 0, 200, 10, 100, "The other players. Muting the game mutes them too."),
        sl("voice_range", "Hearing range", 60, 1000, 20, 260, "How far voices carry, in stage units. Menus: full."),
    ]
}

/// The signal meter's row key; the microphone test's (never saved); the per-player mute rows' prefix (never saved).
pub const VOICE_METER: &str = "voice_meter";
pub const VOICE_TEST: &str = "voice_test";
pub const VOICE_MUTE_PLAYER: &str = "voice_mute_p";

fn toggle(key: &str, label: &str, dflt: bool, live: bool, help: &str) -> Row {
    let v = cfg_val(key).map_or(dflt, |v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "yes" | "true"));
    Row { key: key.into(), label: label.into(), kind: Kind::Toggle, value: v as i32, live, help: help.into(), note: String::new() }
}

/// The output-device list, enumerated once off the game thread (WASAPI enumeration takes ~100 ms, and the first
/// `Overlay::new` runs on the first tick of a match: a fight-frame hitch). Host state on the system heap
/// (`SysStatic`): a rollback load never rewinds it.
enum DevState {
    Idle,
    Pending,
    Ready(Vec<String>),
}
static DEVICES: melee_engine::arena::SysStatic<DevState> = melee_engine::arena::SysStatic::new(|| DevState::Idle);

/// Start enumerating the output devices on a helper thread (once); `Overlay::new` then takes the list without waiting.
pub fn prefetch_devices() {
    let start = DEVICES.with(|d| if matches!(d, DevState::Idle) { *d = DevState::Pending; true } else { false });
    if start {
        let _ = std::thread::Builder::new().name("audio-devices".into()).spawn(|| {
            let v = melee_audio::output::list_devices();
            DEVICES.with(|d| *d = DevState::Ready(v));
        });
    }
}

/// The device list: the prefetched one, or enumerated here when no prefetch was started (as before); None while the
/// prefetch is still running (the row is filled at the first look).
fn cached_devices() -> Option<Vec<String>> {
    let st = DEVICES.with(|d| match d { DevState::Idle => Some(None), DevState::Pending => None, DevState::Ready(v) => Some(Some(v.clone())) });
    match st {
        Some(Some(v)) => Some(v),
        Some(None) => Some(melee_audio::output::list_devices()),
        None => None,
    }
}

impl Overlay {
    /// The device row of a list built while the prefetch was running: filled at the first look.
    fn fill_devices(&mut self) {
        if !self.devices_pending {
            return;
        }
        let v = cached_devices().unwrap_or_else(melee_audio::output::list_devices);
        self.devices_pending = false;
        for p in &mut self.pages {
            for r in &mut p.rows {
                if r.key == "audio_device" {
                    *r = device_row(&v);
                }
            }
        }
    }

    /// The GAME page shows "Unlock everything" (and settings.cfg `unlock_all` is read: play.rs). Off: hidden and forced on,
    /// hidden until the owner has tried it on a fresh card and an old card (Dec 11).
    pub const UNLOCK_ALL_ROW: bool = false;

    /// The pages from the current settings; `volume` the live master volume.
    pub fn new(volume: i32) -> Overlay {
        // Live: the presenter and the pacer take these at once (presentation only). Aspect ratio's 16:9 (widescreen) is
        // live in the renderer mode (the game's view hooks keep answering 4:3). MSAA is baked into every pipeline (the
        // sample count), so it waits for the next launch.
        let mut video = vec![
            aspect_row(),
            choice("fullscreen", "Fullscreen", &[("Off", "off"), ("Borderless", "borderless"), ("Exclusive", "exclusive")], "off", false, "Alt and Enter switch it at any time."),
            window_row(),
            toggle("vsync", "VSync", true, true, "Off: present as fast as the cap allows."),
            choice("fps_cap", "Frame cap", &[("Off", "off"), ("60", "60"), ("120", "120"), ("144", "144"), ("165", "165"), ("240", "240")], "off", true, "Frames shown per second. The game always runs at 60."),
            toggle("interp", "Interpolation", false, true, "Drawn frames in between, for testing. Off: 60 a second."),
            choice("interp_mode", "Interpolation mode", &[("Interpolate", "interpolate"), ("Extrapolate", "extrapolate")], "interpolate", true, "Extrapolate adds no latency."),
            quality_row(),
            choice("render_scale", "Render scale", &[("Auto", "auto"), ("1x", "1"), ("2x", "2"), ("3x", "3"), ("4x", "4"), ("6x", "6"), ("8x", "8")], "auto", true, "Times 480 lines. Auto follows the window."),
            msaa_row(),
            aniso_row(),
        ];
        sync_quality_rows(&mut video);
        let devices = cached_devices();
        let devices_pending = devices.is_none();
        let audio = vec![Row {
            key: "volume".into(),
            label: "Master volume".into(),
            kind: Kind::Slider { lo: 0, hi: 100, step: 5 },
            value: volume,
            live: true,
            help: "The output only. The game's mix stays as it is.".into(),
            note: String::new(),
        },
        slider("music", "Music", 100, "The music only. Master volume comes on top."),
        slider("sfx", "SFX", 100, "Every sound but the music: fighters, stages, menus, announcer."),
        device_row(&devices.unwrap_or_default()),
        audio_mode_row(),
        audio_buffer_row()];
        let mut audio = audio;
        audio.extend(voice_rows());
        let overlays = vec![
            toggle("overlay", "Performance HUD", false, true, "Frame rate and times. Online: ping and rollbacks. Key: F3."),
            toggle("input_display", "Input display", false, true, "Sticks, triggers and buttons of each port. Key: F6."),
            toggle("lcancel_indicator", "L-cancel indicator", false, true, "L-cancel timing of each player's last landing. Key: F5."),
            toggle("no_screen_shake", "No screen shake", false, true, "The picture only. The game itself does not change. Key: F7."),
        ];
        let game = vec![
            // pc_unlock_all (melee_engine): offline only (play.rs); netplay and the online select always have everything
            toggle("unlock_all", "Unlock everything", true, false, "Offline: off, your save decides what is unlocked. Online has it all."),
            toggle("skip_intro", "Skip intro movie", false, false, "Boot straight to the title."),
            choice("input_delay", "Offline delay", &[("0", "0"), ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6"), ("7", "7"), ("8", "8")], "0", false, "Frames, offline matches only: practise netplay's delay."),
            // read as each Slippi-wire match connects (np_hud::online_delay_setting): live from the next match
            {
                // shows the delay a match uses (an out-of-range or garbled settings.cfg value as np_hud reads it)
                let mut r = choice("online_delay", "Online delay", &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6"), ("7", "7"), ("8", "8")], "2", true, "Frames, Slippi online: more means fewer rollbacks. Next match.");
                r.value = crate::np_hud::online_delay_setting() - 1;
                r
            },
            // the label is Melee Unlocked's (owner approval pending, 12-09)
            toggle("early_inputs", "Early inputs", true, false, "Sends stick and button changes ahead of their frame."),
            // Slippi's optional codes (melee_core::codes), offline only (play.rs: never netplay or a replay)
            toggle("skip_results", "Skip results", false, false, "Offline VS: back to character select after each match."),
            choice("frozen_stages", "Frozen stages", &[("Off", "off"), ("Stadium", "stadium"), ("All", "all")], "off", false, "Offline: Stadium frozen. All: Yoshi's, Dream Land, FD."),
            toggle("no_wobble", "Disable wobbling", false, false, "Offline: the Ice Climbers' 4th grab hit breaks the grab."),
            toggle("ledge_grab_limit", "Ledge grab limit", false, false, "Offline time-outs: more than 45 ledge grabs loses."),
            link_handler_row(),
            // Slippi's "Mods: Tournament" gameplay set (melee_core::codes::PRESET_TOURNAMENT), offline only (play.rs)
            toggle("tournament_mode", "Tournament mode", false, false, "Offline: neutral spawns and the freeze glitch fix."),
            toggle("check_updates", "Check for updates", true, false, "Asks melee.rs at each start. Nothing about you is sent."),
            Row::action("check_updates_now", "Check now", "Check melee.rs for a newer version right now."),
        ];
        // Unlock everything is hidden while UNLOCK_ALL_ROW is off
        let game: Vec<Row> = game.into_iter().filter(|r| Self::UNLOCK_ALL_ROW || r.key != "unlock_all").collect();
        // CHAT (chat.rs): Melee Unlocked's chat settings, live
        let chat = vec![
            choice("chat_mode", "Chat", &[("Everyone", "0"), ("Friends, Direct", "1"), ("Off", "2")], "0", true, "Who you see and can write to over a Slippi connection."),
            choice("chat_time", "Timestamps", &[("Off", "0"), ("h:mm", "1"), ("h:mm:ss", "2")], "1", true, "The time before each line."),
            toggle("chat_hide_words", "Hide words", true, true, "Listed words show as asterisks."),
            choice("chat_feed_size", "Chat size", &[("Small", "0"), ("Normal", "1"), ("Large", "2")], "1", true, "The size of the lines on screen."),
            choice("chat_feed_pos", "Chat in a match", &[("Automatic", "0"), ("Bottom right", "1"), ("Side", "2"), ("Top right", "3")], "0", true, "Where the lines sit during a match."),
            toggle("chat_css_show", "Chat on the select", true, true, "Show chat on the online character select."),
            choice("chat_pad_layout", "Pad keyboard", &[("Wheel", "0"), ("Grid", "1")], "0", true, "The keyboard that Z and D-pad Up open first."),
        ];
        // the looks lists on the character select have them
        let skins = if crate::cosmetics_convert::looks() { Vec::new() } else { crate::cosmetics::list(&crate::cosmetics::dir()) };
        let pick = crate::cosmetics::chosen(&skins);
        let mut slots: Vec<String> = skins.iter().map(|s| s.slot.clone()).collect();
        slots.dedup();
        for slot in slots {
            let mut opts = vec![("Vanilla".to_string(), "none".to_string())];
            opts.extend(skins.iter().filter(|s| s.slot == slot).map(|s| (s.name.clone(), s.name.clone())));
            let value = pick.get(&slot).and_then(|n| opts.iter().position(|o| o.1.eq_ignore_ascii_case(n))).unwrap_or(0) as i32;
            video.push(Row {
                key: format!("skin_{slot}"),
                label: format!("Skin {}", crate::cosmetics::slot_file(&slot).trim_end_matches(".dat")),
                kind: Kind::Choice(opts),
                value,
                live: true,
                help: "Exact-skeleton skins only: hashes cannot change.".into(),
                note: String::new(),
            });
        }
        crate::cosmetics::portrait_rows(&mut video);
        // SESSION: the exits that work in every scene and mode, whatever owns START (the game's pause, a mod)
        let act = |key: &str, label: &str, help: &str| Row { key: key.into(), label: label.into(), kind: Kind::Action, value: 0, live: true, help: help.into(), note: String::new() };
        let session = vec![
            act("menu", "Return to main menu", "Leave this scene for the main menu."),
            act("quit", "Quit game", "Close the game."),
        ];
        // LADDER (ladder_client.rs): labels and the status line are set each tick from the ladder thread's view; the
        // words are labels only (docs/rust-port/notes/ladder-client.md lists them)
        // "Save my replays" and its line: owner-approved text (Dec 12), verbatim
        let ladder = vec![
            act(LADDER_ACCOUNT, "Sign in", ""),
            act(LADDER_STATUS, "Status", ""),
            toggle(SAVE_MY_REPLAYS, "Save my replays", true, true, "Saved replays improve rankings and highlights. Names and connect codes are removed first."),
        ];
        // CONTROLS: built from the pads at its first showing (controls_page.rs); Rumble until then
        let controls = vec![Row::toggle_row(crate::controls_page::RUMBLE, "Rumble", true, "")];
        Overlay {
            open: false,
            opens: Opens::default(),
            menu: false,
            used: String::new(),
            pages: vec![Page { name: "SESSION", rows: session }, Page { name: "LADDER", rows: ladder }, Page { name: "VIDEO", rows: video }, Page { name: "AUDIO", rows: audio }, Page { name: "OVERLAYS", rows: overlays }, Page { name: "GAME", rows: game }, Page { name: crate::controls_page::PAGE, rows: controls }, Page { name: "CHAT", rows: chat }],
            page: 0,
            row: 0,
            owner: None,
            prev: [0; 4],
            was_connected: [true; 4],
            settle: [0; 4],
            held: 0,
            stick_prev: 0,
            f1_prev: false,
            swallow: [0; 4],
            changes: Vec::new(),
            save: true,
            notice: None,
            shown: false,
            last_quads: 0,
            window_mode: false,
            devices_pending,
            ticker: None,
            ticker_low: false,
            voice_notice: "",
            controls: crate::controls_page::State::new(),
            listen: None,
            listen_escaped: false,
            masked: [0; 4],
            guard: [0; 4],
            pushed: [false; 4],
            last_mask_port: None,
        }
    }

    fn row_mut(&mut self, key: &str) -> Option<&mut Row> {
        self.pages.iter_mut().flat_map(|p| p.rows.iter_mut()).find(|r| r.key == key)
    }

    /// The preset the render scale / MSAA / filtering rows now match (Custom: none).
    fn sync_quality(&mut self) {
        for p in &mut self.pages {
            sync_quality_rows(&mut p.rows);
        }
    }

    /// Left / right on the Quality row: the next preset (Custom is only shown, never picked: from it, right is Low and
    /// left High). Each row the preset changes is saved and reported as if it had been changed by hand.
    fn pick_quality(&mut self, d: i32) {
        let n = QUALITY_PRESETS.len() as i32;
        let cur = self.row_mut(QUALITY).map_or(n, |q| q.value);
        let next = if cur >= n { if d > 0 { 0 } else { n - 1 } } else { (cur + d).rem_euclid(n) };
        let p = QUALITY_PRESETS[next as usize];
        let (mut later, mut env) = (false, false);
        for (key, want) in [("render_scale", p.1), ("msaa", p.2), ("anisotropy", p.3)] {
            let Some(r) = self.row_mut(key) else { continue };
            let Some(v) = preset_option(r, want) else { continue };
            if r.value != v {
                r.value = v;
                later |= !r.live;
                env |= self.commit(key);
            }
        }
        self.sync_quality();
        // on a device where two presets resolve to the same rows (no MSAA, filtering capped), the row shows the one
        // picked, so left / right keep moving through all three
        if let Some(q) = self.row_mut(QUALITY) {
            if q.value < n {
                q.value = next;
            }
        }
        let n = if later { "anti-aliasing next launch" } else { "applied" };
        self.set_notice(&if env { BY_LAUNCH.into() } else { format!("{}: {n}", p.0) });
    }

    /// The launcher's settings window: no game to return to, so SESSION holds only "Close settings" (`action:quit`);
    /// opens at once on `tab` (his `--settings-tab` names; ones we have no page for open VIDEO).
    pub fn into_window(mut self, tab: Option<&str>) -> Overlay {
        self.window_mode = true;
        self.fill_devices();
        self.open = true;
        self.pages.retain(|p| p.name != "LADDER");
        // only the game's own check answers "Check now"
        for p in &mut self.pages {
            p.rows.retain(|r| r.key != "check_updates_now");
        }
        if let Some(s) = self.pages.iter_mut().find(|p| p.name == "SESSION") {
            s.rows.retain(|r| r.key == "quit");
            if let Some(r) = s.rows.first_mut() {
                r.label = "Close settings".into();
                r.help = "Every change is already saved.".into();
            }
        }
        self.page = 1;
        if let Some(t) = tab {
            self.select_page(t);
        }
        self
    }

    /// Show the page named `name` (case-insensitive). False: no such page.
    pub fn select_page(&mut self, name: &str) -> bool {
        match self.pages.iter().position(|p| p.name.eq_ignore_ascii_case(name)) {
            Some(i) => {
                self.page = i;
                self.row = 0;
                true
            }
            None => false,
        }
    }

    pub fn page_name(&self) -> &'static str {
        self.pages[self.page].name
    }

    /// Its rows are on screen: the overlay's, the window's or a menu page's.
    pub fn active(&self) -> bool {
        self.open || self.menu
    }

    /// The game's menu shows the rows of `page` from now on, or none.
    pub fn show(&mut self, page: Option<&str>) {
        self.stop();
        self.notice = None;
        self.menu = page.is_some_and(|p| self.select_page(p));
        if self.menu {
            self.fill_devices();
        }
    }

    /// Whatever a page of the menu started is over: a view, a press-to-bind, a remap pass. The rest is as after a close.
    fn stop(&mut self) {
        self.listen = None;
        self.controls.stop();
        if self.menu && std::mem::take(&mut self.open) {
            self.owner.take().into_iter().for_each(|p| self.release(p));
        }
    }

    /// The rows of `page` as the menu shows them: only what the disc's font draws, no section titles. None while a live
    /// view has their place.
    pub fn lines(&self, page: &str) -> Vec<Line> {
        if self.controls.view.is_some() && page == crate::controls_page::PAGE {
            return Vec::new();
        }
        let remap = crate::controls_page::remap_prompt(&self.controls, self.listening());
        let notice = |r: &Row| self.notice.as_ref().filter(|_| r.key == self.used).map(|n| &*n.0);
        let rows = self.pages.iter().filter(|p| p.name == page).flat_map(|p| &p.rows);
        rows.filter(|r| !matches!(r.kind, Kind::Header)).map(|r| self.line(r, remap.as_deref().or(notice(r)))).collect()
    }

    /// `said`: what stands in place of its help.
    fn line(&self, r: &Row, said: Option<&str>) -> Line {
        let text = |s: &str, max| if s.is_empty() { String::new() } else { fit(s, max) };
        let (value, now) = match r.key.as_str() {
            k if self.listening() == Some(k) => (self.prompt().into(), format!("{} now. Wait to cancel.", self.prompt())),
            VOICE_METER => signal().1,
            LADDER_STATUS => (r.note.clone(), String::new()),
            _ => (r.shown(), r.note.clone()),
        };
        // 90: the owner's sentence about replays, the one text longer than two lines
        let mut help = text(if now.is_empty() { &r.help } else { &now }, 90);
        let step = matches!(r.kind, Kind::Toggle | Kind::Choice(_) | Kind::Slider { .. });
        if let Some(said) = said {
            help = fit(said, 70);
        } else if step && crate::display::launch_env(&r.key).is_some() {
            help = BY_LAUNCH.into();
        } else if !r.live && !help.contains("Next launch") {
            help += " Next launch.";
        }
        Line { key: r.key.clone(), label: text(&r.label, 18), value: text(&value, 16), step, off: false, help }
    }

    /// The port that opened it (None: the keyboard, before a pad took it).
    pub fn owner_port(&self) -> Option<usize> {
        self.owner
    }

    /// The CONTROLS row waiting for a press, if any.
    pub fn listening(&self) -> Option<&str> {
        self.listen.as_ref().map(|l| l.0.as_str())
    }

    /// What a press-to-bind waits for.
    fn prompt(&self) -> &'static str {
        if self.controls.device == Some(melee_platform::controls::Device::Keyboard) { "Press a key" } else { "Press a button" }
    }

    /// Start a press-to-bind on the CONTROLS row `key`, selecting it so the page scrolls to it (Remap all).
    pub fn start_listen(&mut self, key: &str) -> bool {
        let Some(ri) = self.rows().iter().position(|r| r.key == key) else { return false };
        self.row = ri;
        self.listen = Some((key.to_string(), crate::controls_page::LISTEN_TICKS));
        self.listen_escaped = false;
        eprintln!("settings overlay: {key} waits for a press");
        true
    }

    /// End a press-to-bind: `Some(i)` picks choice `i` of the row (a change, as left / right would make), None
    /// cancels it.
    pub fn finish_listen(&mut self, value: Option<i32>) {
        let Some((key, _)) = self.listen.take() else { return };
        let Some(v) = value else {
            self.notice = Some(("Cancelled".into(), 120));
            return;
        };
        if self.select_row(&key) {
            self.change(v - self.rows()[self.row].value);
        }
    }

    /// Replace a page's rows (CONTROLS, rebuilt), keeping the selected row by its key.
    pub fn replace_rows(&mut self, page: &str, rows: Vec<Row>) {
        let Some(pi) = self.pages.iter().position(|p| p.name == page) else { return };
        let sel = (self.page == pi).then(|| self.pages[pi].rows.get(self.row).map(|r| r.key.clone())).flatten();
        self.pages[pi].rows = rows;
        if self.page == pi {
            let n = self.pages[pi].rows.len();
            self.row = sel.and_then(|k| self.pages[pi].rows.iter().position(|r| !k.is_empty() && r.key == k)).unwrap_or(self.row.min(n.saturating_sub(1)));
            self.skip_headers(1);
        }
    }

    /// A readout row's value.
    pub fn set_readout(&mut self, key: &str, text: &str) {
        for r in self.pages.iter_mut().flat_map(|p| p.rows.iter_mut()) {
            if r.key == key {
                if let Kind::Readout(t) = &mut r.kind {
                    if t != text {
                        *t = text.into();
                    }
                }
            }
        }
    }

    /// The panel's notice line (bottom), for two and a half seconds.
    pub fn set_notice(&mut self, s: &str) {
        self.notice = Some((s.into(), 150));
    }

    /// Off a section title: the next selectable row in direction `d` (+1 down, -1 up).
    fn skip_headers(&mut self, d: i32) {
        let n = self.rows().len();
        for _ in 0..n {
            if !self.rows().get(self.row).is_some_and(|r| matches!(r.kind, Kind::Header)) {
                return;
            }
            self.row = (self.row as i32 + d).rem_euclid(n as i32) as usize;
        }
    }

    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// A row's current stored value (the caller syncs rows the keyboard shortcuts changed).
    pub fn set_value(&mut self, key: &str, on: bool) {
        for p in &mut self.pages {
            for r in &mut p.rows {
                if r.key == key && matches!(r.kind, Kind::Toggle) {
                    r.value = on as i32;
                }
            }
        }
    }

    /// Sets toggle `key` and saves it to settings.cfg, as a change would, but reports no change (the ladder thread's
    /// answer about the account's "Save my replays": nothing goes back to the site).
    pub fn set_saved(&mut self, key: &str, on: bool) {
        self.set_value(key, on);
        if self.save {
            let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
            s.set_str(key, if on { "1" } else { "0" });
        }
    }

    /// Whether a row applies at once (live) or is saved for the next launch.
    pub fn set_live(&mut self, key: &str, live: bool) {
        for r in self.pages.iter_mut().flat_map(|p| p.rows.iter_mut()) {
            if r.key == key {
                r.live = live;
            }
        }
    }

    /// A row's (live, stored value, note), for checks.
    pub fn row_state(&self, key: &str) -> Option<(bool, String, String)> {
        self.pages.iter().flat_map(|p| p.rows.iter()).find(|r| r.key == key).map(|r| (r.live, r.stored(), r.note.clone()))
    }

    /// Make the row `key` the current one. False: it is gone.
    fn select_row(&mut self, key: &str) -> bool {
        let at = self.pages.iter().enumerate().find_map(|(pi, p)| Some((pi, p.rows.iter().position(|r| r.key == key)?)));
        (self.page, self.row) = at.unwrap_or((self.page, self.row));
        at.is_some()
    }

    /// Step a row as the pad's left / right would (`d` -1 / +1), recording the change.
    pub fn step_row(&mut self, key: &str, d: i32) -> bool {
        self.used = key.into();
        let found = self.select_row(key);
        if found {
            self.change(d);
        }
        found
    }

    /// A on a row of the menu's page, on `port`. What reads a controller from then on has the overlay's masks: it is open
    /// until that ends.
    pub fn press_row(&mut self, key: &str, port: usize) {
        use crate::controls_page::{BIND, CALIB, LIVE, REMAP};
        self.used = key.into();
        if self.select_row(key) {
            if key.starts_with(BIND) || [LIVE, CALIB, REMAP].contains(&key) {
                (self.open, self.owner) = (true, Some(port));
            }
            self.press();
        }
    }

    /// A on the current row. True: a command that closes the overlay (the CONTROLS ones stay).
    fn press(&mut self) -> bool {
        let Some(r) = self.rows().get(self.row) else { return false };
        let key = r.key.clone();
        if matches!(r.kind, Kind::Action) {
            eprintln!("settings overlay: action:{key}");
            self.changes.push(Change { key: format!("action:{key}"), value: "1".into(), live: true });
            return !key.starts_with("ctl_") && key != "check_updates_now";
        }
        if key.starts_with(crate::controls_page::BIND) {
            // press-to-bind: the next key or button on the device is the row's (controls_page.rs)
            self.start_listen(&key);
        } else {
            self.change(1);
        }
        false
    }

    pub fn set_note(&mut self, key: &str, note: String) {
        for p in &mut self.pages {
            for r in &mut p.rows {
                if r.key == key {
                    r.note = note.clone();
                }
            }
        }
    }

    /// A row's label (the LADDER rows change with the ladder's state).
    pub fn set_label(&mut self, key: &str, label: &str) {
        for r in self.pages.iter_mut().flat_map(|p| p.rows.iter_mut()) {
            if r.key == key && r.label != label {
                r.label = label.into();
            }
        }
    }

    /// An action row's sub-line (an action row shows its help there).
    pub fn set_help(&mut self, key: &str, help: &str) {
        for r in self.pages.iter_mut().flat_map(|p| p.rows.iter_mut()) {
            if r.key == key && r.help != help {
                r.help = help.into();
            }
        }
    }

    /// F1, or the combo on port `owner`.
    fn call(&mut self, owner: Option<usize>) {
        if self.opens == Opens::Page && (self.menu || !self.open) {
            self.stop();
            melee_modes::tu::mnsettings::request();
        } else {
            self.toggle_open(owner);
        }
    }

    fn toggle_open(&mut self, owner: Option<usize>) {
        self.open = !self.open;
        if self.open {
            (self.page, self.row) = self.list()[0];
        }
        self.owner = if self.open { owner } else { None };
        self.held = 0;
        // a stick already pushed when it opens is no step (it moved the cursor, or changed a row, on the opening tick)
        self.stick_prev = 0x0F;
        self.listen = None;
        eprintln!("settings overlay: {}{}", if self.open { "open" } else { "closed" }, owner.map_or(String::new(), |p| format!(" (port {})", p + 1)));
    }

    fn rows(&self) -> &[Row] {
        &self.pages[self.page].rows
    }

    /// The small list's rows, as page and row.
    fn list(&self) -> Vec<(usize, usize)> {
        let all = || self.pages.iter().enumerate().flat_map(|(p, page)| (0..page.rows.len()).map(move |r| (p, r)));
        LIST.iter().flat_map(|key| all().filter(move |&(p, r)| self.pages[p].rows[r].key.starts_with(key))).collect()
    }

    /// `d` rows down, round the ends: on a page of the launcher's window, else on the small list.
    fn walk(&mut self, d: i32) {
        self.notice = None; // it was about the row the cursor leaves
        if self.window_mode {
            self.row = (self.row as i32 + d).rem_euclid(self.rows().len().max(1) as i32) as usize;
            return self.skip_headers(d);
        }
        let list = self.list();
        let at = list.iter().position(|&at| at == (self.page, self.row)).map_or(0, |at| (at as i32 + d).rem_euclid(list.len() as i32));
        (self.page, self.row) = list[at as usize];
    }

    fn change(&mut self, d: i32) {
        let (pi, ri) = (self.page, self.row);
        let r = &mut self.pages[pi].rows[ri];
        if r.key == QUALITY {
            return self.pick_quality(d);
        }
        if r.key.is_empty() || !r.step(d) {
            return;
        }
        let key = r.key.clone();
        self.commit(&key);
        if matches!(key.as_str(), "render_scale" | "msaa" | "anisotropy") {
            self.sync_quality();
        }
    }

    /// Save and report the row `key`'s new value (its notice, the caller's change). True: a launch option overrides it.
    fn commit(&mut self, key: &str) -> bool {
        let Some(r) = self.pages.iter().flat_map(|p| p.rows.iter()).find(|r| r.key == key) else { return false };
        let (key, value, live) = (r.key.clone(), r.stored(), r.live);
        let mut env = crate::display::launch_env(&key).is_some();
        // Aspect ratio: its 16:9 is widescreen, so a launcher's MELEE_WIDESCREEN decides that part at the next launch when
        // it disagrees with the pick (display.rs resolve_aspect)
        let aspect = (key == "aspect").then(|| melee_gx::render::PresentAspect::parse(&value).unwrap_or_default());
        if let (Some(a), Some(w)) = (aspect, crate::display::launch_env("widescreen")) {
            env |= matches!(w.trim().to_ascii_lowercase().as_str(), "1" | "on" | "yes" | "true") != a.wide();
        }
        // the CONTROLS page's own rows live in its files (controls_page.rs), not settings.cfg
        // (a CONTROLS port row in an online fight is refused: not saved either, controls_page::apply)
        let fight_port = key.starts_with(crate::controls_page::PORT) && self.controls.online_fight;
        if self.save && key != "volume" && key != LINK_HANDLER && key != VOICE_TEST && !key.starts_with(VOICE_MUTE_PLAYER) && !crate::controls_page::own_file(&key) && !fight_port {
            let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
            match aspect {
                // with the widescreen key launchers and older builds read, so the two never disagree
                Some(a) => crate::display::save_aspect(&mut s, a),
                None => s.set_str(&key, &value),
            }
        }
        // the camera widescreen mode is fixed for the run: 16:9 on / off waits for the next launch (the fit is live)
        let later = aspect.is_some_and(|a| melee_engine::view::camera_mode() && a.wide() != melee_engine::view::widescreen());
        // a live change shows itself; only a change that waits (or that the environment overrides) gets a notice
        if env || !live || later {
            self.set_notice(if env { BY_LAUNCH } else { "Saved. Next launch." });
        }
        eprintln!("settings overlay: {key} = {value}{}", if live { " (live)" } else { " (next launch)" });
        self.changes.push(Change { key, value, live });
        env
    }

    /// The input boundary. `live`: this tick's controller pads (not a replay's); `four`: what the game gets, masked
    /// on the owner's port while open when `mask` (never for a replay feed). `keys`: gd-ui keyboard events (F1 handled
    /// by the caller as `f1`). Returns whether the keyboard should be captured.
    pub fn input(&mut self, live: &[PADStatus; 4], four: &mut [PADStatus; 4], mask: bool, f1: bool, keys: &[u32]) -> bool {
        self.masked = [0; 4];
        let mut edges = [0u16; 4];
        for p in 0..4 {
            // a pad that just (re)connected (the GC adapter reclaimed after Alt-Tab: every port reads "no
            // controller" while it is suspended, then its first reports) gives no presses for RECONNECT_SETTLE
            // ticks: its first report is compared with nothing real, and a held D-pad Down + Start there opened the
            // overlay on its own (Dec 7). Its state becomes the baseline instead.
            let connected = live[p].err == PAD_ERR_NONE;
            if connected && !self.was_connected[p] {
                self.settle[p] = RECONNECT_SETTLE;
            }
            self.was_connected[p] = connected;
            edges[p] = if self.settle[p] > 0 {
                if live[p].button & !self.prev[p] & PAD_BUTTON_START != 0 {
                    eprintln!("settings overlay: port {} just reconnected: its Start is not a press yet", p + 1);
                }
                0
            } else {
                live[p].button & !self.prev[p]
            };
            self.settle[p] = self.settle[p].saturating_sub(1);
            self.prev[p] = live[p].button;
        }
        let before = (self.open, self.owner);
        if self.menu && self.listen.is_none() && !self.controls.busy() {
            self.stop();
        }
        // a CONTROLS view / press-to-bind let its device go (B held at its exit, the input check's held B): that port
        // keeps its held buttons and sticks from the game until released, as a close does (not the owner: masked)
        let mp = self.controls.mask_port;
        if let Some(p) = self.last_mask_port.filter(|&p| mp != Some(p) && self.owner != Some(p)) {
            self.release(p);
        }
        self.last_mask_port = mp;
        if f1 && !self.f1_prev {
            self.call(None);
        }
        self.f1_prev = f1;
        let mut opened_now = false;
        let mut combo = None;
        for p in 0..4 {
            if live[p].err == PAD_ERR_NONE && edges[p] & PAD_BUTTON_START != 0 && live[p].button & PAD_BUTTON_DOWN != 0 {
                self.call(Some(p));
                opened_now = true;
                combo = Some(p);
                if mask {
                    // the Start of the combo never reaches the game (no pause)
                    self.neutral(four, p);
                }
                break;
            }
        }
        if (before.0 && (!self.open || self.owner != before.1)) || (combo.is_some() && !self.open) {
            // closed by F1 or the combo (or closed and opened again by another port's combo on the same tick, or opened by
            // F1 and closed by a combo on one tick): the port
            // that held it (and the combo's) reach the game neutral this tick and keep their held buttons and sticks
            // from it until released, as a B close does (a held Start was a pause)
            for p in 0..4 {
                // and the CONTROLS device a view or a press-to-bind was reading (its port is still masked this tick)
                if before.1 == Some(p) || combo == Some(p) || (before.0 && mp == Some(p)) {
                    self.release(p);
                    if mask {
                        self.neutral(four, p);
                    }
                }
            }
        }
        if let Some((_, t)) = self.notice.as_mut() {
            *t = t.saturating_sub(1);
            if *t == 0 {
                self.notice = None;
            }
        }
        let pushed: [bool; 4] = std::array::from_fn(|p| live[p].stickX.unsigned_abs() > 50 || live[p].stickY.unsigned_abs() > 50);
        for p in 0..4 {
            // a port let go by a close (not the one holding it now, fully masked anyway): its held buttons, and its
            // sticks and triggers until they are back at rest, stay from the game
            self.swallow[p] &= live[p].button;
            let l = &live[p];
            if self.guard[p] > 0 {
                // back at rest (a worn stick or a trigger resting a little in still counts), or two seconds held: that
                // is the player's own input by then
                let rest = [l.stickX, l.stickY, l.substickX, l.substickY].iter().all(|v| v.unsigned_abs() < 40) && l.triggerLeft < 40 && l.triggerRight < 40;
                self.guard[p] = if rest { 0 } else { self.guard[p] - 1 };
            }
            if mask && (!self.open || self.owner != Some(p)) {
                let mut m = self.swallow[p] as u32;
                if self.guard[p] > 0 {
                    m |= melee_platform::pad_read::MASK_ANALOG;
                }
                if m != 0 {
                    melee_platform::pad_read::apply_mask(&mut four[p], m);
                    self.masked[p] = melee_platform::pad_read::merge_mask(self.masked[p], m);
                }
            }
        }
        let was_pushed = std::mem::replace(&mut self.pushed, pushed);
        if !self.open {
            return false;
        }
        if self.owner.is_none() && before.0 && mask {
            // opened from the keyboard: the first pad that moves in it (a new press, or a stick pushed past half) becomes
            // its owner, masked from the game from this tick and the only pad that navigates, so a pad's menu input
            // never reaches the match. Not on the opening tick (a pad already moving is playing), nor in the launcher's
            // settings window (mask off: every pad drives it)
            if let Some(p) = (0..4).find(|&p| live[p].err == PAD_ERR_NONE && self.settle[p] == 0 && (edges[p] != 0 || (pushed[p] && !was_pushed[p]))) {
                self.owner = Some(p);
                eprintln!("settings overlay: port {} took it", p + 1);
            }
        }
        if self.owner.is_none() && mask {
            // still nobody's: any pad may take it at its next read, so the early-input sampler sends no hint for one
            for p in 0..4 {
                self.masked[p] |= melee_platform::pad_read::MASK_PENDING;
            }
        }
        if let Some((_, t)) = self.listen.as_mut() {
            // a press-to-bind takes every press (controls_page.rs reads the device); Escape or the time out cancels
            *t = t.saturating_sub(1);
            let esc = keys.iter().any(|&k| k == 1 << 24 | 2);
            if *t == 0 || esc {
                self.listen_escaped = esc;
                self.finish_listen(None);
            }
            if mask {
                for o in self.owner.into_iter().chain(self.controls.mask_port) {
                    self.neutral(four, o);
                }
            }
            return true;
        }
        // navigation from the owner's pad (or any port when opened from the keyboard), and the keyboard
        let mut btn = 0u16;
        let mut ed = 0u16;
        let mut sy = 0i8;
        let mut sx = 0i8;
        for p in 0..4 {
            // the owner's pad; nobody's yet: the keyboard only in a game (a pad that moves in it took it above, and a
            // held one is playing), every pad in the launcher's settings window (mask off)
            if self.owner == Some(p) || (self.owner.is_none() && !mask) {
                btn |= live[p].button;
                ed |= edges[p];
                if live[p].stickY.unsigned_abs() > sy.unsigned_abs() { sy = live[p].stickY }
                if live[p].stickX.unsigned_abs() > sx.unsigned_abs() { sx = live[p].stickX }
            }
        }
        if opened_now {
            ed = 0;
        }
        ed |= key_edges(keys);
        if self.controls.view.is_some() && self.page_name() == crate::controls_page::PAGE {
            // a CONTROLS live view takes the presses (controls_view.rs): the D-pad, A, B, Start; never the sticks,
            // which are what it shows; no page change, no close. The device it shows is masked from the game too.
            let take = 0xF | PAD_BUTTON_A | PAD_BUTTON_B | PAD_BUTTON_START;
            self.controls.nav |= ed & take;
            self.controls.nav_kb |= key_edges(keys) & take;
            self.held = 0;
            self.stick_prev = 0;
            if mask {
                for o in self.owner.into_iter().chain(self.controls.mask_port) {
                    self.neutral(four, o);
                }
            }
            return true;
        }
        // the stick as a d-pad, with key repeat (15 then every 4 frames, the gd-ui node tree's)
        let dir = |v: i8| if v > 50 { 1 } else if v < -50 { -1 } else { 0 };
        let mut sdir = 0u16;
        if dir(sy) > 0 { sdir |= PAD_BUTTON_UP }
        if dir(sy) < 0 { sdir |= PAD_BUTTON_DOWN }
        if dir(sx) > 0 { sdir |= PAD_BUTTON_RIGHT }
        if dir(sx) < 0 { sdir |= PAD_BUTTON_LEFT }
        let dpad = (btn & 0xF) | sdir;
        let snew = sdir & !(self.stick_prev as u16);
        self.stick_prev = sdir as i8;
        let mut nav = (ed & 0xF) | snew;
        // a new direction starts the count again, also when the stick went across without a rest
        self.held = if dpad == 0 || nav != 0 { 0 } else { self.held + 1 };
        if self.held > 14 && (self.held - 14) % 4 == 0 {
            nav |= dpad;
        }
        let step = |b: u16, back: u16, on: u16| (b & on != 0) as i32 - (b & back != 0) as i32;
        let (down, page) = (step(nav, PAD_BUTTON_UP, PAD_BUTTON_DOWN), step(ed, PAD_TRIGGER_L, PAD_TRIGGER_R | PAD_TRIGGER_Z));
        if down != 0 {
            self.walk(down);
        }
        if page != 0 && self.window_mode {
            self.page = (self.page as i32 + page).rem_euclid(self.pages.len() as i32) as usize;
            self.row = 0;
            self.skip_headers(1);
        }
        if nav & PAD_BUTTON_RIGHT != 0 {
            self.change(1);
        }
        if nav & PAD_BUTTON_LEFT != 0 {
            self.change(-1);
        }
        if ed & PAD_BUTTON_A != 0 && self.press() {
            // the A closes the overlay too (kept from the game until released, as a B close)
            ed |= PAD_BUTTON_B;
        }
        // the owner before a close: the B / Start that closes is the overlay's too (it must not reach the game)
        let owner = self.owner;
        if ed & (PAD_BUTTON_B | PAD_BUTTON_START) != 0 && self.open {
            self.toggle_open(None);
            // the owner's pad only (a keyboard close of a menu no pad took leaves every pad alone)
            if let Some(o) = owner {
                self.release(o);
            }
        }
        // while open the owner's port is the overlay's (an exclusive capture), and the device a CONTROLS view, a
        // press-to-bind or a remap pass reads (controls_page::State::mask_port); keyboard-opened: no port masked
        if mask {
            for o in owner.into_iter().chain(self.controls.mask_port) {
                self.neutral(four, o);
            }
        }
        self.open
    }

    /// Port `p` was let go by a close: its held buttons stay from the game until released, its sticks and triggers
    /// until back at rest (a stick held in the menu is no input for the match underneath).
    fn release(&mut self, p: usize) {
        self.swallow[p] = self.prev[p];
        self.guard[p] = GUARD_TICKS;
    }

    /// Port `p` reaches the game neutral this tick (its connection state kept), and [`Overlay::masked`] says so.
    fn neutral(&mut self, four: &mut [PADStatus; 4], p: usize) {
        let err = four[p].err;
        four[p] = PADStatus::zeroed();
        four[p].err = err;
        self.masked[p] = melee_platform::pad_read::MASK_FULL;
    }

    /// Draw into `b` (gd-ui-v1 batch, band space 640x480, layer MODAL).
    pub fn draw(&mut self, b: &mut Batch, a: &mut Atlas) {
        let a = &*a;
        let t = &theme::THEMES[0];
        if !self.open || self.menu {
            self.last_quads = 0;
            if self.menu && self.controls.view.is_some() {
                // in the page's frame and its colours; what the page would say about a row is said here
                let mut p = Pen::new(0xFFFF);
                p.layer = cmd::LAYER_MODAL;
                let ink = crate::controls_view::Ink { text: 0xFFFFFFFF, muted: 0xCABC9FFF, accent: 0xFFC828FF, div: 0x202438FF, font: cmd::TEXT_SIS };
                crate::controls_view::draw(&self.controls, b, a, &p, ink, 145.0, 108.0, 350.0, 272.0);
                let said = self.notice.as_ref().map_or_else(|| crate::controls_view::hint(&self.controls), |n| n.0.clone());
                // on two lines, as the page has its own (menu_parts.rs `wrap`), and inside its bar at 73:60 too
                let said = said.replacen(". ", ".\n", 1);
                for (i, l) in said.lines().enumerate() {
                    let y = 410.0 - 10.65 * said.lines().count() as f32 + 21.3 * i as f32;
                    b.text(&p, a, 157.0, y, ROLE_VALUE | cmd::TEXT_SIS | 19 << 16, 0xAAAAAAFF, cmd::ALIGN_LEFT, 0.0, l);
                }
            }
            if !self.voice_notice.is_empty() {
                // Hero's muted notice: bottom left, one line, the theme's panel with a warm mark
                let mut p = Pen::new(0xFFFF);
                p.layer = cmd::LAYER_MODAL;
                let s = self.voice_notice;
                let w = a.measure(s, cmd::style(ROLE_VALUE)) + 20.0;
                let (x, y) = (8.0, 480.0 - 22.0 - 10.0);
                b.rect(&p, a, x, y, w, 22.0, t[theme::TOK_PANEL_BG as usize] & 0xFFFF_FF00 | 0xD8, 0.0);
                b.rect(&p, a, x, y, 3.0, 22.0, 0xFFBF66FF, 0.0);
                b.text(&p, a, x + 10.0, y + 4.0, ROLE_VALUE, 0xFFBF66FF, cmd::ALIGN_LEFT, 0.0, s);
            }
            if let Some(s) = self.ticker.as_deref().filter(|s| !s.is_empty()) {
                // the closed overlay's strip: top right, one line, the theme's panel and accent
                let mut p = Pen::new(0xFFFF);
                p.layer = cmd::LAYER_MODAL;
                let w = a.measure(s, cmd::style(ROLE_VALUE)) + 20.0;
                let (x, y) = (640.0 - w - 8.0, if self.ticker_low { 480.0 - 22.0 - 10.0 } else { 8.0 });
                b.rect(&p, a, x, y, w, 22.0, t[theme::TOK_PANEL_BG as usize] & 0xFFFF_FF00 | 0xD8, 0.0);
                b.rect(&p, a, x, y, 3.0, 22.0, t[theme::TOK_ACCENT as usize], 0.0);
                b.text(&p, a, x + 10.0, y + 4.0, ROLE_VALUE, t[theme::TOK_TEXT as usize], cmd::ALIGN_LEFT, 0.0, s);
            }
            return;
        }
        let q0 = b.len();
        if !self.window_mode {
            self.draw_list(b, a);
            self.last_quads = b.len() - q0;
            return;
        }
        let mut p = Pen::new(0xFFFF);
        p.layer = cmd::LAYER_MODAL;
        let (w, h) = (350.0f32, 408.0f32);
        let (x, y) = ((640.0 - w) * 0.5, (480.0 - h) * 0.5);
        let fill = t[theme::TOK_SLICE_FILL as usize] as usize;
        let border = t[theme::TOK_SLICE_BORDER as usize] as usize;
        let sh = t[theme::TOK_SHADOW as usize];
        if sh & 0xFF != 0 {
            let (dx, dy) = (t[theme::TOK_SHADOW_X as usize] as f32, t[theme::TOK_SHADOW_Y as usize] as f32);
            b.rect(&p, a, x + dx, y + dy, w, h, sh, 0.0);
        }
        if t[theme::TOK_GLOW as usize] != 0 {
            b.slice(&p, a, t[theme::TOK_GLOW as usize] as usize, x, y, w, h, t[theme::TOK_BORDER as usize] & 0xFFFF_FF00 | 0x70);
        }
        // opaque, whatever the style's alpha: the screen underneath (a menu's text) read through the rows
        let bg = t[theme::TOK_PANEL_BG as usize] | 0xFF;
        if fill != 0 { b.slice(&p, a, fill, x, y, w, h, bg) } else { b.rect(&p, a, x, y, w, h, bg, 0.0) }
        if border != 0 {
            b.slice(&p, a, border, x, y, w, h, t[theme::TOK_BORDER as usize]);
        }
        let (text, muted, accent, ink, div) = (t[theme::TOK_TEXT as usize], t[theme::TOK_MUTED as usize], t[theme::TOK_ACCENT as usize], t[theme::TOK_ACCENT_INK as usize], t[theme::TOK_DIVIDER as usize]);
        b.text(&p, a, x + 14.0, y + 12.0, ROLE_BIG, text, cmd::ALIGN_LEFT, 0.0, "SETTINGS");
        let view = self.controls.view.is_some() && self.page_name() == crate::controls_page::PAGE;
        let corner = if view { "" } else { "L/R or Tab page  B close" };
        b.text(&p, a, x + w - 14.0, y + 16.0, cmd::ROLE_LABEL, muted, cmd::ALIGN_RIGHT, 0.0, corner);
        // tabs: measured in the face they are drawn in, packed, and scrolled so the open page's tab is whole; a tab
        // that would be cut at the panel's edge is not drawn
        let widths: Vec<f32> = self.pages.iter().map(|pg| a.measure(pg.name, cmd::style(cmd::ROLE_LABEL)) + TAB_PAD * 2.0).collect();
        for (i, (pg, tx)) in self.pages.iter().zip(tab_layout(&widths, self.page, w - 20.0)).enumerate() {
            let Some(tx) = tx else { continue };
            let tx = x + 10.0 + tx;
            if i == self.page {
                b.rect(&p, a, tx, y + 40.0, widths[i], 18.0, accent, 0.0);
            }
            b.text(&p, a, tx + TAB_PAD, y + 43.0, cmd::ROLE_LABEL, if i == self.page { ink } else { muted }, cmd::ALIGN_LEFT, 0.0, pg.name);
        }
        b.rect(&p, a, x + 10.0, y + 62.0, w - 20.0, 1.0, div, 0.0);
        if self.controls.view.is_some() && self.page_name() == crate::controls_page::PAGE {
            // a CONTROLS live view in place of the rows (controls_view.rs), its own line in the help's place
            let ink = crate::controls_view::Ink { text, muted, accent, div, font: 0 };
            crate::controls_view::draw(&self.controls, b, a, &p, ink, x, y + 70.0, w, h - 70.0 - 50.0);
            b.rect(&p, a, x + 10.0, y + h - 46.0, w - 20.0, 1.0, div, 0.0);
            b.text(&p, a, x + 14.0, y + h - 38.0, cmd::ROLE_LABEL, muted, cmd::ALIGN_LEFT, w - 28.0, &crate::controls_view::hint(&self.controls));
            if let Some((n, _)) = &self.notice {
                b.text(&p, a, x + 14.0, y + h - 20.0, ROLE_VALUE, accent, cmd::ALIGN_LEFT, w - 28.0, n);
            }
            self.last_quads = b.len() - q0;
            return;
        }
        let rows = &self.pages[self.page].rows;
        let mut ry = y + 70.0;
        let avail = h - 70.0 - 50.0;
        let pitch = row_pitch(rows.len(), avail);
        // a page longer than the panel scrolls: the selected row stays in view (AUDIO with voice chat's rows)
        let fit = ((avail / pitch).floor() as usize).max(1);
        let first = if rows.len() > fit { self.row.saturating_sub(fit / 2).min(rows.len() - fit) } else { 0 };
        if rows.len() > fit {
            // a scroll bar at the panel's right edge: where the shown rows sit in the page
            let (sy, sh) = (y + 68.0, avail - 4.0);
            b.rect(&p, a, x + w - 6.0, sy, 2.0, sh, div, 0.0);
            b.rect(&p, a, x + w - 6.0, sy + sh * first as f32 / rows.len() as f32, 2.0, sh * fit as f32 / rows.len() as f32, muted, 0.0);
        }
        for (i, r) in rows.iter().enumerate().skip(first).take(fit) {
            let sel = i == self.row;
            if matches!(r.kind, Kind::Header) {
                // a section title: small accent capitals on a rule, as the tab strip's
                let ty = ry + pitch - 24.0;
                let tw = a.measure(&r.label, cmd::style(cmd::ROLE_LABEL));
                b.text(&p, a, x + 14.0, ty, cmd::ROLE_LABEL, accent, cmd::ALIGN_LEFT, 0.0, &r.label);
                b.rect(&p, a, x + 22.0 + tw, ty + 7.0, w - 36.0 - tw, 1.0, div, 0.0);
                ry += pitch;
                continue;
            }
            if sel {
                b.rect(&p, a, x + 8.0, ry - 3.0, w - 16.0, pitch - 4.0, accent & 0xFFFF_FF00 | 0x38, 0.0);
                b.rect(&p, a, x + 8.0, ry - 3.0, 3.0, pitch - 4.0, accent, 0.0);
            }
            // a CONTROLS binding row has no sub-line (twenty "live" tags say nothing; its help line says how): one line,
            // centred, after a dot in the GameCube button's own colour
            let bind = r.key.starts_with(crate::controls_page::BIND);
            let quiet = (bind || crate::controls_page::QUIET.contains(&r.key.as_str())) && r.note.is_empty();
            let ty = if quiet { ry + 7.0 } else { ry };
            let lx = if bind && quiet {
                b.text(&p, a, x + 18.0, ty, ROLE_BODY, crate::controls_page::button_colour(&r.label), cmd::ALIGN_LEFT, 0.0, "●");
                x + 34.0
            } else {
                x + 18.0
            };
            b.text(&p, a, lx, ty, ROLE_BODY, if sel { text } else { muted.max(text & 0xFFFF_FFC0) }, cmd::ALIGN_LEFT, 190.0, &r.label);
            let listening = self.listen.as_ref().is_some_and(|l| l.0 == r.key);
            let v = if listening {
                // press-to-bind: the prompt blinks in the value's place
                let t = self.listen.as_ref().map_or(0, |l| l.1);
                if t / 20 % 2 == 0 { self.prompt().into() } else { String::new() }
            } else {
                r.shown()
            };
            if !v.is_empty() {
                let s = if sel && !listening && !matches!(r.kind, Kind::Readout(_)) { format!("◀ {v} ▶") } else { v };
                b.text(&p, a, x + w - 16.0, ty, ROLE_VALUE, if sel { accent } else { text }, cmd::ALIGN_RIGHT, 150.0, &s);
            }
            let tag = if matches!(r.kind, Kind::Meter) || quiet {
                ""
            } else if !r.note.is_empty() {
                r.note.as_str()
            } else if matches!(r.kind, Kind::Action) {
                r.help.as_str()
            } else if r.live {
                "live"
            } else {
                "next launch"
            };
            b.text(&p, a, x + 18.0, ry + 14.0, cmd::ROLE_LABEL, muted & 0xFFFF_FFA0, cmd::ALIGN_LEFT, w - 36.0, tag);
            if matches!(r.kind, Kind::Meter) {
                // the microphone's level after gain; the threshold line in Open mic
                let cfg = melee_voice::settings();
                let ((level, lit), (now, why)) = signal();
                let (mx, mw) = (x + 150.0, w - 170.0);
                b.rect(&p, a, mx, ry + 2.0, mw, 8.0, div, 0.0);
                b.rect(&p, a, mx, ry + 2.0, mw * level.clamp(0, 100) as f32 / 100.0, 8.0, if lit { accent } else { muted }, 0.0);
                if cfg.mode == 1 {
                    b.rect(&p, a, mx + mw * cfg.threshold as f32 / 100.0 - 1.0, ry - 1.0, 2.0, 14.0, 0xF2C94CFF, 0.0);
                }
                b.text(&p, a, x + 18.0, ry + 14.0, cmd::ROLE_LABEL, muted & 0xFFFF_FFA0, cmd::ALIGN_LEFT, w - 36.0, if why.is_empty() { &now } else { &why });
                ry += pitch;
                continue;
            }
            if let Kind::Slider { lo, hi, .. } = r.kind {
                let f = (r.value - lo) as f32 / (hi - lo).max(1) as f32;
                b.rect(&p, a, x + 200.0, ry + 18.0, 100.0, 3.0, div, 0.0);
                b.rect(&p, a, x + 200.0, ry + 18.0, 100.0 * f, 3.0, accent, 0.0);
            }
            ry += pitch;
        }
        b.rect(&p, a, x + 10.0, y + h - 46.0, w - 20.0, 1.0, div, 0.0);
        // the help line; an action row's help is its sub-line already (the LADDER page showed the account twice)
        if let Some(s) = crate::controls_page::remap_prompt(&self.controls, self.listening()) {
            // Remap all: which button is asked for, in the help's place
            b.text(&p, a, x + 14.0, y + h - 38.0, cmd::ROLE_LABEL, accent, cmd::ALIGN_LEFT, w - 28.0, &s);
        } else if let Some(r) = rows.get(self.row).filter(|r| !matches!(r.kind, Kind::Action)) {
            b.text(&p, a, x + 14.0, y + h - 38.0, cmd::ROLE_LABEL, muted, cmd::ALIGN_LEFT, w - 28.0, &r.help);
        }
        if let Some((n, _)) = &self.notice {
            b.text(&p, a, x + 14.0, y + h - 20.0, ROLE_VALUE, accent, cmd::ALIGN_LEFT, w - 28.0, n);
        }
        self.last_quads = b.len() - q0;
    }

    /// The small list: the picture dims, the rows stand in the disc's font, the selected one gold.
    fn draw_list(&self, b: &mut Batch, a: &Atlas) {
        const FONT: i32 = ROLE_BODY | cmd::TEXT_SIS | 20 << 16;
        let (list, said) = (self.list(), self.notice.as_ref().map(|n| &*n.0));
        let mut p = Pen::new(0xFFFF);
        p.layer = cmd::LAYER_MODAL;
        p.window = true; // a wide picture's sides too
        b.rect(&p, a, 0.0, 0.0, 16384.0, 16384.0, 0x000000B0, 0.0);
        p.window = false;
        for (i, &at) in list.iter().enumerate() {
            let (row, lit) = (&self.pages[at.0].rows[at.1], at == (self.page, self.row));
            let (line, y) = (self.line(row, said), 225.0 + 30.0 * (i as f32 - 0.5 * list.len() as f32));
            let ink = if lit { 0xFFC828FF } else { 0xFFFFFFFF };
            let value = if lit && line.step { format!("◀ {} ▶", line.value) } else { line.value };
            b.text(&p, a, 160.0, y, FONT, ink, cmd::ALIGN_LEFT, 0.0, &row.label);
            b.text(&p, a, 480.0, y, FONT, ink, cmd::ALIGN_RIGHT, 0.0, &value);
            if lit {
                b.text(&p, a, 320.0, 440.0, ROLE_VALUE | cmd::TEXT_SIS | 15 << 16, 0xFFFFFFFF, cmd::ALIGN_CENTER, 0.0, &line.help);
            }
        }
    }

    /// Anything to draw this tick (open, or the closed overlay's ticker or voice notice).
    pub fn wants_draw(&self) -> bool {
        self.open || self.ticker.is_some() || !self.voice_notice.is_empty()
    }
}

/// The microphone's level after gain, lit where it is loud enough; the same as text, and why there is none. Whoever shows
/// it keeps the microphone open.
fn signal() -> ((i32, bool), (String, String)) {
    let cfg = melee_voice::settings();
    if !cfg.enabled {
        return ((0, false), ("Off".into(), "Voice chat is off.".into()));
    }
    melee_voice::capture::meter_keepalive();
    let level = (melee_voice::capture::mic_level() * 100.0) as i32;
    let (lit, word) = heard(cfg.mode == 1, level >= cfg.threshold);
    ((level, lit), (format!("{level}, {word}"), melee_voice::capture::microphone_error()))
}

/// What it takes for the others to hear it. Not whether they do now: voice chat may be muted, or no match running.
fn heard(open_mic: bool, over: bool) -> (bool, &'static str) {
    match (open_mic, over) {
        (false, _) => (true, "hold key"),
        (true, true) => (true, "loud enough"),
        (true, false) => (false, "too quiet"),
    }
}

/// The gd-ui keyboard events as pad edges (Enter A, Escape B, the arrows the D-pad, Tab R).
fn key_edges(keys: &[u32]) -> u16 {
    keys.iter()
        .filter(|&&k| k >> 24 == 1)
        .map(|&k| match k & 0xFF_FFFF {
            1 => PAD_BUTTON_A,
            2 => PAD_BUTTON_B,
            4 => PAD_BUTTON_UP,
            5 => PAD_BUTTON_DOWN,
            6 => PAD_BUTTON_LEFT,
            7 => PAD_BUTTON_RIGHT,
            8 => PAD_TRIGGER_R,
            _ => 0,
        })
        .fold(0, |a, b| a | b)
}

/// A tab's padding each side of its name.
const TAB_PAD: f32 = 5.0;
/// The gap between tabs.
const TAB_GAP: f32 = 2.0;

/// The tab strip (pure, tested): each tab's x in the strip (`None`: not drawn, it would be cut at an edge), packed
/// left to right and scrolled just enough that the open tab `sel` is whole within `avail`.
pub fn tab_layout(widths: &[f32], sel: usize, avail: f32) -> Vec<Option<f32>> {
    let mut xs = Vec::with_capacity(widths.len());
    let mut x = 0.0;
    for w in widths {
        xs.push(x);
        x += w + TAB_GAP;
    }
    let scroll = xs.get(sel).zip(widths.get(sel)).map_or(0.0, |(sx, sw)| (sx + sw - avail).max(0.0));
    xs.iter().zip(widths).map(|(&tx, &tw)| Some(tx - scroll).filter(|&t| t >= 0.0 && t + tw <= avail + 0.5)).collect()
}

/// The row pitch: 34 as before, roomier (up to 40) when a page has few rows, so a row's sub-line has air below it.
pub fn row_pitch(rows: usize, avail: f32) -> f32 {
    (avail / rows.max(1) as f32).clamp(34.0, 40.0)
}

/// CPU raster of a UI frame over a dark background (`MELEE_OVERLAY_SHOT`, headless checks): band space at 2x.
pub fn raster(frame: &melee_gx::ui::UiFrame, a: &Atlas) -> (u32, u32, Vec<u8>) {
    let (w, h) = (1280u32, 960u32);
    (w, h, crate::setflow::raster(frame, a, w, h))
}

#[cfg(test)]
mod tests {
    /// The menu's font has every letter of the rows, and they have room there. What comes from outside is cut.
    #[test]
    fn every_text_can_be_drawn_and_fits() {
        use melee_modes::tu::nucleus_page::drawable;
        let o = Overlay::new(40);
        let controls = melee_platform::controls::DEVICES.into_iter().flat_map(crate::controls_page::rows_of);
        for r in o.pages.into_iter().flat_map(|p| p.rows).chain(controls).filter(|r| !matches!(r.kind, Kind::Header)) {
            // "Return to main menu" is on the small list only
            assert!(drawable(&r.label) == r.label && (r.label.len() <= 18 || r.key == "menu"), "{}", r.label);
            let room = if r.live { 70 } else { 70 - " Next launch.".len() };
            assert!(drawable(&r.help) == r.help && (r.help.len() <= room || r.key == SAVE_MY_REPLAYS), "{}: {}", r.key, r.help);
            let Kind::Choice(c) = &r.kind else { continue };
            // after the first, the names of the PC's own devices
            let ours = if ["audio_device", "voice_device"].contains(&r.key.as_str()) { 1 } else { c.len() };
            for (shown, _) in &c[..ours] {
                assert_eq!(fit(shown, 16), shown.replace(['(', ')'], ""), "{}", r.key);
            }
        }
        for (open_mic, over) in [(false, false), (true, false), (true, true)] {
            let s = format!("100, {}", heard(open_mic, over).1);
            assert_eq!(fit(&s, 16), s);
        }
    }

    #[test]
    fn rows_that_wait_say_so() {
        let o = Overlay::new(40);
        for (r, l) in o.pages.iter().flat_map(|p| p.rows.iter().zip(o.lines(p.name))) {
            assert_eq!(l.help.ends_with(" Next launch."), !r.live, "{}", r.key);
        }
        for (page, key, name, decides) in [("GAME", "ledge_grab_limit", "MELEE_LEDGE_GRAB_LIMIT", true), ("VIDEO", "interp_mode", "MELEE_INTERP_MODE", true), ("SESSION", "quit", "MELEE_QUIT", false)] {
            std::env::set_var(name, "1");
            let l = o.lines(page).into_iter().find(|l| l.key == key).unwrap();
            std::env::remove_var(name);
            assert_eq!(l.help == "A launch option sets this one.", decides, "{key}");
        }
    }

    /// The game hands its own answers down at the start: they are no launch options of the player's.
    #[test]
    fn a_start_sets_no_launch_options() {
        crate::display::Display::resolve(&[], &mut |_| None).unwrap().apply();
        let mut o = Overlay::new(40);
        o.save = false;
        // the online menus' runs cannot switch it on: it waits
        crate::play_net::sync_interp_row(&mut o, true);
        let help = o.lines("VIDEO").into_iter().find(|l| l.key == "interp").unwrap().help;
        assert!(help.starts_with("Next launch: ") && help.len() <= 70 && melee_modes::tu::nucleus_page::drawable(&help) == help, "{help}");
        for key in ["vsync", "fps_cap", "interp", "render_scale", "aspect", "msaa"] {
            o.notice = None;
            assert!(o.step_row(key, 1));
            assert!(o.notice.iter().all(|n| n.0 == "Saved. Next launch."), "{key}: {:?}", o.notice);
        }
    }

    /// The launcher's window has no game to answer "Check now".
    #[test]
    fn the_window_leaves_out_check_now() {
        let has = |o: &Overlay| o.row_state("check_updates_now").is_some();
        assert!(has(&Overlay::new(40)) && !has(&Overlay::new(40).into_window(None)));
    }

    #[test]
    fn old_tab_names_open_video() {
        for (tab, page) in [("customize", "VIDEO"), ("mods", "VIDEO"), ("gecko", "VIDEO"), ("audio", "AUDIO")] {
            assert_eq!(Overlay::new(40).into_window(Some(tab)).page_name(), page);
        }
    }

    /// The LADDER page's "Save my replays": a live toggle, On by default, with the owner-approved line (Dec 12).
    #[test]
    fn ladder_page_has_save_my_replays() {
        let o = Overlay::new(40);
        let ladder = o.pages.iter().find(|p| p.name == "LADDER").expect("the LADDER page");
        let r = ladder.rows.iter().find(|r| r.key == SAVE_MY_REPLAYS).expect("the row");
        assert_eq!(r.label, "Save my replays");
        assert_eq!(r.help, "Saved replays improve rankings and highlights. Names and connect codes are removed first.");
        assert!(matches!(r.kind, Kind::Toggle) && r.live);
    }

    use super::*;

    fn pad(b: u16) -> PADStatus {
        let mut p = PADStatus::zeroed();
        p.button = b;
        p
    }

    #[test]
    fn quality_preset_sets_its_rows_and_a_row_edit_makes_it_custom() {
        let mut o = Overlay::new(40);
        o.save = false;
        let q = |o: &Overlay| o.row_state(QUALITY).unwrap().1;
        let v = |o: &Overlay, k: &str| o.row_state(k).unwrap().1;
        // the defaults (auto, MSAA off, 16x filtering) are Medium, whatever the host's settings.cfg holds
        for (k, want) in [("render_scale", "auto"), ("msaa", "1"), ("anisotropy", "16")] {
            let r = o.row_mut(k).unwrap();
            r.value = preset_option(r, want).unwrap();
        }
        o.sync_quality();
        assert_eq!(q(&o), "medium");
        // right: High; each changed row is reported with its own live flag, the preset itself never
        o.take_changes();
        o.step_row(QUALITY, 1);
        assert_eq!(q(&o), "high");
        assert_eq!((v(&o, "render_scale"), v(&o, "msaa"), v(&o, "anisotropy")), ("auto".into(), "4".into(), "16".into()));
        let ch = o.take_changes();
        assert!(ch.iter().all(|c| c.key != QUALITY));
        assert_eq!(ch, vec![Change { key: "msaa".into(), value: "4".into(), live: false }]);
        // editing one of its rows: Custom
        o.step_row("anisotropy", -1);
        assert_eq!(q(&o), "custom");
        // from Custom, right is Low
        o.step_row(QUALITY, 1);
        assert_eq!(q(&o), "low");
        assert_eq!((v(&o, "render_scale"), v(&o, "msaa"), v(&o, "anisotropy")), ("1".into(), "1".into(), "1".into()));
        // left from Low wraps to High; left from Custom is High
        o.step_row(QUALITY, -1);
        assert_eq!(q(&o), "high");
        o.step_row("render_scale", 1);
        assert_eq!(q(&o), "custom");
        o.step_row(QUALITY, -1);
        assert_eq!(q(&o), "high");
        let only = |r: &mut Row, keep: &[&str]| {
            if let Kind::Choice(c) = &mut r.kind {
                c.retain(|x| keep.contains(&x.1.as_str()));
            }
            r.value = 0;
        };
        // low-spec mode (aniso_row offers only Off): the presets still tell apart by scale and MSAA, filtering is
        // Off in each, and a pick never reports a filtering change (the saved level stays)
        only(o.row_mut("anisotropy").unwrap(), &["1"]);
        o.sync_quality();
        assert_eq!(q(&o), "high");
        o.take_changes();
        for want in ["low", "medium", "high", "low"] {
            o.step_row(QUALITY, 1);
            assert_eq!(q(&o), want);
            assert_eq!(v(&o, "anisotropy"), "1");
        }
        assert!(o.take_changes().iter().all(|c| c.key != "anisotropy"));
        // a device with no MSAA past 1x either: High resolves to Medium's rows, yet right still walks
        // Medium -> High -> Low
        only(o.row_mut("msaa").unwrap(), &["1"]);
        o.step_row(QUALITY, 1);
        assert_eq!(q(&o), "medium");
        o.step_row(QUALITY, 1);
        assert_eq!(q(&o), "high");
        o.step_row(QUALITY, 1);
        assert_eq!(q(&o), "low");
    }

    #[test]
    fn open_navigate_change_close() {
        let mut o = Overlay::new(40);
        o.save = false;
        let idle = [PADStatus::zeroed(); 4];
        let mut four = idle;
        // hold down, then start on port 2: opens, the Start is masked
        let mut l = idle;
        l[1] = pad(PAD_BUTTON_DOWN);
        o.input(&l, &mut four, true, false, &[]);
        l[1] = pad(PAD_BUTTON_DOWN | PAD_BUTTON_START);
        let mut four = l;
        assert!(o.input(&l, &mut four, true, false, &[]));
        assert_eq!(four[1].button, 0);
        assert_eq!(o.masked, [0, melee_platform::pad_read::MASK_FULL, 0, 0], "the opening tick reports port 2 masked (sampler, delay queue)");
        // down over Music and SFX: A toggles the HUD
        for b in [0, PAD_BUTTON_DOWN, 0, PAD_BUTTON_DOWN, 0, PAD_BUTTON_DOWN, 0, PAD_BUTTON_A, 0] {
            let mut l = idle;
            l[1] = pad(b);
            let mut four = l;
            o.input(&l, &mut four, true, false, &[]);
            assert_eq!(four[1].button, 0, "the owner's port is masked while open");
            assert_eq!(o.masked, [0, melee_platform::pad_read::MASK_FULL, 0, 0]);
        }
        let c = o.take_changes();
        assert_eq!(c, vec![Change { key: "overlay".into(), value: "1".into(), live: true }]);
        // other ports reach the game untouched
        let mut l = idle;
        l[0] = pad(PAD_BUTTON_A);
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        assert_eq!(four[0].button, PAD_BUTTON_A);
        // a replay feed is never masked
        let mut l = idle;
        l[1] = pad(PAD_BUTTON_X);
        let mut four = l;
        o.input(&l, &mut four, false, false, &[]);
        assert_eq!(four[1].button, PAD_BUTTON_X);
        assert_eq!(o.masked, [0; 4], "nor reported");
        // draw: quads, then B closes
        let mut b = Batch::with_capacity(256);
        let mut a = Atlas::new();
        o.draw(&mut b, &mut a);
        assert!(o.last_quads > 50);
        let mut l = idle;
        l[1] = pad(PAD_BUTTON_B);
        let mut four = l;
        assert!(!o.input(&l, &mut four, true, false, &[]));
        assert_eq!(four[1].button, 0, "the closing B never reaches the game");
        assert_eq!(o.masked, [0, melee_platform::pad_read::MASK_FULL, 0, 0], "the closing tick is masked whole");
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        assert_eq!(four[1].button, 0, "nor while it stays held");
        assert_eq!(o.masked, [0, PAD_BUTTON_B as u32, 0, 0], "then only the held B");
        let mut four = idle;
        o.input(&idle, &mut four, true, false, &[]);
        assert_eq!(o.masked, [0; 4], "released: nothing masked");
        let mut l = idle;
        l[1] = pad(PAD_BUTTON_B);
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        assert_eq!(four[1].button, PAD_BUTTON_B, "a new press after the release does");
        // keyboard: F1 opens, Escape closes
        o.input(&idle, &mut idle.clone(), true, true, &[]);
        assert!(o.open);
        o.input(&idle, &mut idle.clone(), true, false, &[1 << 24 | 2]);
        assert!(!o.open);
    }

    fn listed(o: &Overlay) -> String {
        Vec::from_iter(o.list().into_iter().map(|(p, r)| &*o.pages[p].rows[r].key)).join(" ")
    }

    #[test]
    fn the_list_holds_these_rows() {
        assert_eq!(listed(&Overlay::new(40)), "volume music sfx overlay input_display lcancel_indicator no_screen_shake voice_muted menu quit");
    }

    #[test]
    fn players_in_voice_join_the_list() {
        let mut o = Overlay::new(40);
        o.voice_players(&[1, 3]);
        assert!(listed(&o).ends_with(" voice_muted voice_mute_p1 voice_mute_p3 menu quit"));
        o.select_row("voice_mute_p3");
        for (left, on) in [(&[3][..], "voice_mute_p3"), (&[][..], "volume")] {
            o.voice_players(left);
            assert_eq!(o.rows()[o.row].key, on);
        }
    }

    /// Up and down go round it.
    #[test]
    fn the_list_never_turns_pages() {
        let mut o = Overlay::new(40);
        o.save = false;
        let mut press = |b: u16, f1: bool| {
            for (b, f1) in [(b, f1), (0, false)] {
                let mut live = [PADStatus::zeroed(); 4];
                live[0] = pad(b);
                o.input(&live, &mut live.clone(), true, f1, &[]);
            }
            o.rows()[o.row].key.clone()
        };
        assert_eq!(press(0, true), "volume");
        for b in [PAD_TRIGGER_L, PAD_TRIGGER_R, PAD_TRIGGER_Z] {
            assert_eq!(press(b, false), "volume");
        }
        assert_eq!([PAD_BUTTON_UP, PAD_BUTTON_DOWN, PAD_BUTTON_DOWN].map(|b| press(b, false)), ["quit", "volume", "music"]);
        for t in 0..40 {
            let mut live = [PADStatus::zeroed(); 4];
            live[0].stickY = if t < 20 { -100 } else { 100 };
            o.input(&live, &mut live.clone(), true, false, &[]);
        }
        assert_eq!(o.rows()[o.row].key, "music", "down, then up with no rest between: as far back");
    }

    /// The ladder's status is a value, so A on it is refused. The bar has the whole of it, in words.
    #[test]
    fn the_ladders_status_is_a_value() {
        let mut o = Overlay::new(40);
        o.set_note(LADDER_STATUS, "Zest ZEST#2 1-0  N01".into());
        o.set_help(LADDER_STATUS, "Zest ZEST#2 1-0  No connection");
        let l = o.lines("LADDER").remove(1);
        assert_eq!((&*l.value, &*l.help), ("Zest ZEST 2 1...", "Zest ZEST 2 1-0 No connection"));
    }

    /// The ladder's strip and voice chat's notice, while the list is closed.
    #[test]
    fn the_strip_and_the_notice_stay() {
        let (mut o, mut a) = (Overlay::new(40), Atlas::new());
        let mut drawn = |o: &mut Overlay| {
            let mut b = Batch::with_capacity(256);
            o.draw(&mut b, &mut a);
            b.len()
        };
        assert_eq!(drawn(&mut o), 0);
        o.ticker = Some("Ranked: searching".into());
        let strip = drawn(&mut o);
        o.voice_notice = "Voice chat muted (F5)";
        assert!(strip > 2 && drawn(&mut o) > strip + 2);
    }

    /// Every way the overlay closes keeps the owner's held buttons from the game until released (the closing tick
    /// neutral); a keyboard-opened overlay hands its pad to the first port that moves in it; a press-to-bind masks the
    /// owner. Other ports pass untouched throughout. `masked` says the same as `four` on every tick.
    #[test]
    fn every_close_and_owner_is_masked() {
        use melee_platform::pad_read::{apply_mask, MASK_ANALOG, MASK_PENDING};
        const F: u32 = melee_platform::pad_read::MASK_FULL;
        let idle = [PADStatus::zeroed(); 4];
        let same = |a: &PADStatus, b: &PADStatus| (a.button, a.stickX, a.stickY, a.substickX, a.substickY, a.triggerLeft, a.triggerRight, a.err) == (b.button, b.stickX, b.stickY, b.substickX, b.substickY, b.triggerLeft, b.triggerRight, b.err);
        // one tick: port 2 (index 1) holds `b1` and the stick at `x1`, port 1 (index 0) holds A; returns what the game
        // got and the mask, after checking the mask says exactly what was done to each port
        let step_m = |o: &mut Overlay, b1: u16, x1: i8, f1: bool, keys: &[u32], mask: bool| {
            let mut l = idle;
            l[0] = pad(PAD_BUTTON_A);
            l[1] = pad(b1);
            l[1].stickX = x1;
            let mut four = l;
            o.input(&l, &mut four, mask, f1, keys);
            for p in 0..4 {
                let mut want = l[p];
                apply_mask(&mut want, o.masked[p]);
                assert!(same(&want, &four[p]), "port {p}: masked {:#x} does not describe what the game got", o.masked[p]);
            }
            (four, o.masked.map(|m| m & !MASK_PENDING))
        };
        let step = |o: &mut Overlay, b1: u16, x1: i8, f1: bool, keys: &[u32]| step_m(o, b1, x1, f1, keys, true);
        // opened and closed with the combo on port 2: Start + Down held over the close never reach the game
        let mut o = Overlay::new(40);
        o.save = false;
        step(&mut o, PAD_BUTTON_DOWN, 0, false, &[]);
        step(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START, 0, false, &[]);
        assert!(o.open);
        step(&mut o, PAD_BUTTON_DOWN, 0, false, &[]);
        let (four, m) = step(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START, 0, false, &[]);
        assert!(!o.open);
        assert_eq!((four[1].button, m[1]), (0, F), "the closing combo tick is neutral");
        let (four, m) = step(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START, 0, false, &[]);
        assert_eq!((four[1].button, m[1] & 0xFFFF), (0, (PAD_BUTTON_DOWN | PAD_BUTTON_START) as u32), "held: still kept (no pause)");
        assert_eq!((four[0].button, m[0]), (PAD_BUTTON_A, 0), "port 1 untouched");
        let (four, _) = step(&mut o, 0, 0, false, &[]);
        assert_eq!(four[1].button, 0);
        assert_eq!(step(&mut o, PAD_BUTTON_START, 0, false, &[]).0[1].button, PAD_BUTTON_START, "a new press goes through");
        // opened by port 2, closed with F1 while port 2 holds B and the stick: neutral, then B kept until released and
        // the stick until it is back at rest
        let mut o = Overlay::new(40);
        o.save = false;
        step(&mut o, PAD_BUTTON_DOWN, 0, false, &[]);
        step(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START, 0, false, &[]);
        step(&mut o, 0, 0, false, &[]);
        let (four, m) = step(&mut o, PAD_BUTTON_B, 90, true, &[]);
        assert!(!o.open);
        assert_eq!((four[1].button, four[1].stickX, m[1]), (0, 0, F));
        let (four, m) = step(&mut o, PAD_BUTTON_B, 90, false, &[]);
        assert_eq!((four[1].button, four[1].stickX, m[1]), (0, 0, PAD_BUTTON_B as u32 | MASK_ANALOG), "B and the stick kept");
        let (four, m) = step(&mut o, 0, 10, false, &[]);
        assert_eq!((four[1].stickX, m[1]), (10, 0), "at rest: the pad is the game's again");
        assert_eq!(step(&mut o, 0, 90, false, &[]).0[1].stickX, 90);
        // opened from the keyboard while port 2 already runs: nothing taken at the open, nor while the stick stays;
        // the first new movement (a press, or the stick pushed again) makes that port the owner, masked from then on
        let mut o = Overlay::new(40);
        o.save = false;
        step(&mut o, 0, 90, false, &[]);
        let (four, m) = step(&mut o, 0, 90, true, &[]);
        assert!(o.open);
        assert_eq!((four[0].button, four[1].stickX, m), (PAD_BUTTON_A, 90, [0; 4]), "the opening tick takes nothing");
        assert_eq!(o.masked[1] & MASK_PENDING, MASK_PENDING, "but the sampler sends no hint while nobody has it");
        let r0 = o.row;
        let (four, _) = step(&mut o, 0, 90, false, &[]);
        assert_eq!((four[1].stickX, o.owner, o.row), (90, None, r0), "a held stick is no movement in it (and moved no row)");
        step(&mut o, 0, 0, false, &[]);
        let (four, m) = step(&mut o, 0, 90, false, &[]);
        assert_eq!(o.owner, Some(1));
        assert_eq!((four[1].stickX, m[1], four[0].button, m[0]), (0, F, PAD_BUTTON_A, 0), "port 2 took it: masked from this tick");
        assert_eq!(o.masked[0] & MASK_PENDING, 0, "owned: no more pending");
        // a press-to-bind keeps the owner masked
        o.listen = Some(("ctl_bind_0".into(), 300));
        let (four, m) = step(&mut o, PAD_BUTTON_X, 0, false, &[]);
        assert_eq!((four[1].button, m[1], four[0].button), (0, F, PAD_BUTTON_A));
        o.listen = None;
        // B from the owner closes it
        step(&mut o, PAD_BUTTON_B, 0, false, &[]);
        assert!(!o.open);
        // a pad press on the tick F1 opens it is the game's, not the menu's (it neither closes nor moves it)
        let mut o = Overlay::new(40);
        o.save = false;
        step(&mut o, 0, 0, false, &[]);
        let (four, m) = step(&mut o, PAD_BUTTON_B, 0, true, &[]);
        assert!(o.open && o.owner.is_none());
        assert_eq!((four[1].button, m[1]), (PAD_BUTTON_B, 0));
        // nobody's: a held stick drives nothing however long it is held (no key repeat from an unowned pad)
        let r0 = (o.page, o.row);
        for _ in 0..40 {
            let (four, _) = step(&mut o, PAD_BUTTON_B, 90, false, &[]);
            assert_eq!(four[1].stickX, if o.owner.is_some() { 0 } else { 90 });
        }
        assert_eq!(o.owner, Some(1), "the stick pushed after the open took it");
        o.owner = None;
        o.pushed = [true; 4];
        for _ in 0..40 {
            step(&mut o, PAD_BUTTON_B, 90, false, &[]);
        }
        assert_eq!(((o.page, o.row), o.owner), (r0, None), "held all along: nothing moved, nobody took it");
        // a pad that reconnects with its stick pushed does not take it during the reconnect settle
        let mut gone = idle;
        gone[0] = pad(PAD_BUTTON_A); // held on: a new press would take it
        gone[1].err = PAD_ERR_NO_CONTROLLER;
        o.input(&gone, &mut gone.clone(), true, false, &[]);
        o.pushed = [false; 4];
        step(&mut o, 0, 90, false, &[]);
        assert_eq!(o.owner, None, "reconnected with the stick held: not a new push");
        // F1 opens it and port 2's combo closes it on the same tick: port 2's held Start still never pauses
        let mut o = Overlay::new(40);
        o.save = false;
        step(&mut o, PAD_BUTTON_DOWN, 0, false, &[]);
        let (four, m) = step(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START, 0, true, &[]);
        assert!(!o.open);
        assert_eq!((four[1].button, m[1]), (0, F));
        assert_eq!(step(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START, 0, false, &[]).0[1].button, 0, "held Start: no pause");
        // a keyboard close of a menu nobody took leaves every pad alone
        let mut o = Overlay::new(40);
        o.save = false;
        step(&mut o, PAD_BUTTON_B, 0, false, &[]);
        step(&mut o, PAD_BUTTON_B, 0, true, &[]);
        let (four, m) = step(&mut o, PAD_BUTTON_B, 0, false, &[1 << 24 | 2]);
        assert!(!o.open);
        let (four2, m2) = step(&mut o, PAD_BUTTON_B, 0, false, &[]);
        assert_eq!((four[1].button, m[1], four2[1].button, m2), (PAD_BUTTON_B, 0, PAD_BUTTON_B, [0; 4]));
        // the launcher's settings window (mask off): no pad is taken, nothing masked, a close swallows nothing
        let mut o = Overlay::new(40).into_window(None);
        o.save = false;
        let (four, m) = step_m(&mut o, PAD_BUTTON_X, 90, false, &[], false);
        assert_eq!((four[1].button, four[1].stickX, m, o.owner), (PAD_BUTTON_X, 90, [0; 4], None));
        // another port's combo while port 2 owns it: closed and reopened by port 1; port 2 is let go
        let mut o = Overlay::new(40);
        o.save = false;
        step(&mut o, PAD_BUTTON_DOWN, 0, false, &[]);
        step(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START, 0, false, &[]);
        assert_eq!(o.owner, Some(1));
        let mut l = idle;
        l[0] = pad(PAD_BUTTON_DOWN);
        l[1] = pad(PAD_BUTTON_Y);
        o.input(&l, &mut l.clone(), true, false, &[]);
        l[0] = pad(PAD_BUTTON_DOWN | PAD_BUTTON_START);
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        assert!(!o.open, "port 1's combo closes it");
        assert_eq!((four[0].button, four[1].button, o.masked[0], o.masked[1]), (0, 0, F, F));
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        assert_eq!((four[0].button, four[1].button), (0, 0), "both keep their held buttons from the game");
    }

    /// `mnsettings::asked` is the whole program's: one test at a time.
    static ASKED: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The combo and F1 with `opens`. One tick each: whether the overlay is open, whether the pages are asked for, and
    /// what the game gets of port 2's buttons.
    fn calls(opens: Opens) -> impl FnMut(u16, bool) -> (bool, bool, u16) {
        let mut o = Overlay::new(40);
        o.opens = opens;
        move |b, f1| {
            let live = [pad(0), pad(b), pad(0), pad(0)];
            let mut four = live;
            assert_eq!(o.input(&live, &mut four, true, f1, &[]), o.open);
            (o.open, melee_modes::tu::mnsettings::asked(), four[1].button)
        }
    }
    const COMBO: u16 = PAD_BUTTON_DOWN | PAD_BUTTON_START;

    #[test]
    fn f1_on_a_menu_asks_for_the_page() {
        let _one = ASKED.lock();
        let mut tick = calls(Opens::Page);
        assert_eq!(tick(PAD_BUTTON_DOWN, false), (false, false, PAD_BUTTON_DOWN));
        assert_eq!(tick(COMBO, false), (false, true, 0));
        assert_eq!(tick(COMBO, false), (false, false, 0), "held: not the menu's, and no second request");
        tick(0, false);
        assert_eq!(tick(PAD_BUTTON_START, false), (false, false, PAD_BUTTON_START), "a new press goes through");
        assert_eq!(tick(PAD_BUTTON_START, true), (false, true, PAD_BUTTON_START));
        assert_eq!(tick(0, true), (false, false, 0), "F1 held");
    }

    #[test]
    fn f1_elsewhere_opens_the_list() {
        let _one = ASKED.lock();
        let mut tick = calls(Opens::List);
        assert_eq!(tick(0, true), (true, false, 0));
        tick(0, false);
        assert_eq!(tick(0, true), (false, false, 0));
        tick(PAD_BUTTON_DOWN, false);
        assert_eq!(tick(COMBO, false), (true, false, 0));
    }

    /// What a page of the menu starts has the pad that started it, until it ends by itself, after its time, with B or
    /// with the page. Another pad plays on all the while, and nothing is held back later.
    #[test]
    fn a_binding_from_the_page_masks_and_ends_clean() {
        use crate::controls_page::{self as cp, CALIB, LISTEN_TICKS, LIVE, REMAP};
        use melee_platform::aurora::{NativeButton as N, RawGamepad};
        use melee_platform::pad_read::{GamepadSource, InputMode};
        use melee_platform::{controls::Device, profiles::Family};
        let dir = std::env::temp_dir().join(format!("page_bind_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut pads = melee_platform::PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(Default::default()), None);
        pads.set_ignore_adapter(true);
        let mut o = Overlay::new(40);
        o.save = false;
        o.controls.bindings_file = Some(dir.join("port-settings.ini"));
        o.controls.profiles_file = Some(dir.join("controllers.ini"));
        // one tick in the game's order: port 1 holds `button`, its stick at `x`, and presses A on the row `row`; port 2
        // holds up. Returns port 1's button and stick, before and after the masks
        let mut tick = |o: &mut Overlay, button: Option<N>, x: i16, row: Option<&str>| {
            let pad = |b: Option<N>, left_x| Some(RawGamepad { family: Family::XInput, name: "Xbox".into(), buttons: b.into_iter().collect(), left_x, ..Default::default() });
            pads.gamepads = GamepadSource::Fixed([pad(button, x), pad(Some(N::DpadUp), 0), None, None]);
            let mut live = [PADStatus::zeroed(); 4];
            pads.read(&mut live);
            let mut four = live;
            o.input(&live, &mut four, true, false, &[]);
            row.into_iter().for_each(|r| o.press_row(r, 0));
            let changes = o.take_changes();
            cp::tick(o, &mut pads, &live, &changes);
            assert_eq!((four[1].button, live[1].button != 0), (live[1].button, true), "port 2");
            [live, four].map(|p| (p[0].button, p[0].stickX))
        };
        let bind = &*format!("{}0", cp::BIND);
        let wait = LISTEN_TICKS as usize;
        // the row, the button held soon after, the tick the page goes, and the ticks it all takes. The first with a device
        // that is not there: no port to check, and the pad that opened the view ends it
        o.controls.device = Some(Device::GameCube);
        for (row, button, leave, ticks) in [
            (LIVE, Some(N::East), 0, 6),
            (bind, Some(N::West), 0, 6),
            (bind, None, 0, wait + 2),
            (LIVE, Some(N::East), 0, 6),
            (CALIB, Some(N::East), 0, 6),
            (REMAP, None, 0, 2 * wait + 6),
            (bind, None, 4, 5),
            (LIVE, None, 4, 5),
            (CALIB, None, 4, 5),
            (REMAP, None, 4, 5),
        ] {
            o.show(Some(cp::PAGE));
            tick(&mut o, None, 0, None);
            tick(&mut o, None, 30000, Some(row));
            assert!(o.open, "{row}");
            for t in 1..=ticks {
                if t == leave {
                    o.show(None);
                }
                let [live, game] = tick(&mut o, button.filter(|_| t > 2), 30000, None);
                assert!(live.1 > 50 && game == (0, 0), "{row}, tick {t}: {game:?}");
                assert_eq!(o.lines(cp::PAGE).is_empty(), o.controls.view.is_some());
            }
            assert!(!o.open && o.owner.is_none() && o.listening().is_none() && !o.controls.busy() && o.controls.mask_port.is_none(), "{row}");
            if let Some((said, _)) = o.notice.clone() {
                assert!(o.lines(cp::PAGE).iter().all(|l| (l.help == said) == (l.key == row)), "{row}: {said}");
            }
            tick(&mut o, None, 0, None);
            let [live, game] = tick(&mut o, Some(N::North), 30000, None);
            assert!(live.0 != 0 && game == live, "{row}: held back {game:?}");
            tick(&mut o, None, 0, None);
            (o.controls.device, o.controls.dirty) = (Some(Device::Pad(Family::XInput)), true);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Dec 7: Alt-Tab back into the game reclaimed the GC adapter ("resumed (window focused) - reclaiming"), and the
    /// overlay opened on its own: the ports read "no controller" while the adapter was suspended, and the first reports
    /// after the reopen counted as a D-pad Down + Start press. A pad that just reconnected gives no presses for a
    /// moment; a real combo after that still opens it.
    #[test]
    fn a_reconnected_pad_never_opens_the_overlay() {
        let mut o = Overlay::new(40);
        o.save = false;
        let idle = [PADStatus::zeroed(); 4];
        let mut gone = idle;
        gone[0].err = PAD_ERR_NO_CONTROLLER;
        // suspended (Alt-Tab away): no controller on port 1
        for _ in 0..5 {
            o.input(&gone, &mut gone.clone(), true, false, &[]);
        }
        // the first reports after the reopen read Down + Start
        let mut combo = idle;
        combo[0] = pad(PAD_BUTTON_DOWN | PAD_BUTTON_START);
        for _ in 0..3 {
            let mut four = combo;
            o.input(&combo, &mut four, true, false, &[]);
            assert!(!o.open, "a reconnect's first reports never open the overlay");
            assert_eq!(four[0].button, PAD_BUTTON_DOWN | PAD_BUTTON_START, "and reach the game untouched");
        }
        // released, the settle passes, then a real combo opens it
        for _ in 0..RECONNECT_SETTLE {
            o.input(&idle, &mut idle.clone(), true, false, &[]);
        }
        let mut down = idle;
        down[0] = pad(PAD_BUTTON_DOWN);
        o.input(&down, &mut down.clone(), true, false, &[]);
        o.input(&combo, &mut combo.clone(), true, false, &[]);
        assert!(o.open, "a real Down + Start still opens it");
    }

    #[test]
    fn session_exits() {
        let mut o = Overlay::new(40);
        o.save = false;
        let idle = [PADStatus::zeroed(); 4];
        let press = |o: &mut Overlay, b: u16| {
            let mut l = idle;
            l[0] = pad(b);
            let mut four = l;
            o.input(&l, &mut four, true, false, &[]);
            four[0].button
        };
        press(&mut o, PAD_BUTTON_DOWN);
        press(&mut o, PAD_BUTTON_DOWN | PAD_BUTTON_START);
        assert!(o.open);
        press(&mut o, 0);
        // up from the top, "Quit game", "Return to main menu": A on it asks for it and closes; the A never reaches the game
        for b in [PAD_BUTTON_UP, 0, PAD_BUTTON_UP, 0] {
            press(&mut o, b);
        }
        assert_eq!(press(&mut o, PAD_BUTTON_A), 0);
        assert!(!o.open);
        assert_eq!(o.take_changes(), vec![Change { key: "action:menu".into(), value: "1".into(), live: true }]);
        press(&mut o, 0);
        // F1 (keyboard): at the top again, not on that row; up to "Quit game", A
        o.input(&idle, &mut idle.clone(), true, true, &[]);
        o.input(&idle, &mut idle.clone(), true, false, &[]);
        assert!(o.open && o.rows()[o.row].key == "volume");
        press(&mut o, PAD_BUTTON_UP);
        press(&mut o, 0);
        press(&mut o, PAD_BUTTON_A);
        assert_eq!(o.take_changes(), vec![Change { key: "action:quit".into(), value: "1".into(), live: true }]);
    }

    #[test]
    fn link_handler_row_on_the_game_page() {
        let mut o = Overlay::new(40);
        o.save = false;
        assert!(o.select_page("GAME"));
        let i = o.rows().iter().position(|r| r.key == LINK_HANDLER).expect("the GAME page has the row");
        assert_eq!(o.rows()[i].label, "Open melee links");
        o.open = true;
        o.row = i;
        let before = o.rows()[i].value;
        // A toggles it: a live change, never a settings.cfg key (the OS registration is the state)
        let idle = [PADStatus::zeroed(); 4];
        for b in [PAD_BUTTON_A, 0] {
            let mut l = idle;
            l[0] = pad(b);
            let mut four = l;
            o.input(&l, &mut four, true, false, &[]);
        }
        let want = if before == 0 { "1" } else { "0" };
        assert_eq!(o.take_changes(), vec![Change { key: LINK_HANDLER.into(), value: want.into(), live: true }]);
        // the caller reverts it when the registration failed
        o.set_value(LINK_HANDLER, before != 0);
        assert_eq!(o.rows()[i].value, before);
    }

    /// The CONTROLS page over a pad system with a fixed Xbox pad on port 2 and files in a temp folder (never the
    /// player's): rows, a keyboard key picked and pressed, a gamepad button pressed, the analog rows, rumble.
    #[test]
    fn controls_page_binds_and_saves() {
        use crate::controls_page as cp;
        use melee_platform::aurora::{KeyboardBindings, NativeButton, RawGamepad};
        use melee_platform::pad_read::{GamepadSource, InputMode};
        use melee_platform::profiles::Family;
        use melee_platform::PadSystem;
        use winit::keyboard::KeyCode;
        let dir = std::env::temp_dir().join(format!("a15_controls_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xbox = RawGamepad { family: Family::XInput, name: "Xbox Wireless Controller".into(), ..Default::default() };
        let mut gp: [Option<RawGamepad>; 4] = Default::default();
        gp[1] = Some(xbox.clone());
        let mut pads = PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(gp.clone()), None);
        pads.set_ignore_adapter(true);
        pads.keyboard[0] = KeyboardBindings::preset_default();
        let mut st = [PADStatus::zeroed(); 4];
        pads.read(&mut st);
        let mut o = Overlay::new(40);
        o.save = false;
        o.controls.bindings_file = Some(dir.join("port-settings.ini"));
        o.controls.profiles_file = Some(dir.join("controllers.ini"));
        let idle = [PADStatus::zeroed(); 4];
        let tick = |o: &mut Overlay, pads: &mut PadSystem, b: u16, keys: &[u32]| {
            let mut l = idle;
            l[0] = pad(b);
            let mut four = l;
            o.input(&l, &mut four, true, false, keys);
            let ch = o.take_changes();
            cp::tick(o, pads, &l, &ch);
        };
        o.input(&idle, &mut idle.clone(), true, true, &[]);
        assert!(o.select_page("CONTROLS"));
        tick(&mut o, &mut pads, 0, &[]);
        // built from the pads: the Xbox pad's layout first (the first port with a pad), headers never selected
        assert_eq!(o.controls.device, Some(cp_device(Family::XInput)));
        let keys: Vec<&str> = o.rows().iter().map(|r| r.key.as_str()).collect();
        assert!(keys.contains(&cp::POLL) && keys.contains(&cp::RECAL) && keys.contains(&"pad_port4") && [cp::LIVE, cp::CALIB, cp::REMAP].iter().all(|k| keys.contains(k)) && !keys.contains(&cp::DEADZONE));
        assert_eq!(o.row_state(cp::POLL).map(|r| r.2), Some("No adapter".into()));
        assert!(o.rows().iter().any(|r| r.key == "pad_port2" && r.note == "Now: Xbox Wireless Controller"));
        o.window_mode = true; // the launcher's window goes through the whole page
        for _ in 0..o.rows().len() {
            tick(&mut o, &mut pads, PAD_BUTTON_DOWN, &[]);
            assert!(!matches!(o.rows()[o.row].kind, Kind::Header), "row {} is a header", o.row);
            tick(&mut o, &mut pads, 0, &[]);
        }
        o.window_mode = false;
        // Sticks and triggers: a live view in place of the rows; its deadzone moves from what the pad uses (no section
        // yet: Aurora's 8000 / 32767, 24%) into the family's section; B is back to the rows
        o.row = o.rows().iter().position(|r| r.key == cp::LIVE).unwrap();
        tick(&mut o, &mut pads, PAD_BUTTON_A, &[]);
        assert!(o.open && matches!(o.controls.view, Some(crate::controls_view::View::Live(_))));
        tick(&mut o, &mut pads, 0, &[]);
        assert_eq!(o.controls.snap.map(|s| (s.port, s.rings.profile)), Some((Some(1), false)));
        tick(&mut o, &mut pads, 0, &[1 << 24 | 7]);
        assert!(std::fs::read_to_string(dir.join("controllers.ini")).unwrap().contains("stick_deadzone = 0.25"));
        tick(&mut o, &mut pads, 0, &[]);
        assert_eq!(o.controls.snap.map(|s| s.rings.profile), Some(true));
        assert!((o.controls.snap.unwrap().rings.dz - 0.25).abs() < 1e-6, "the ring moved");
        // down: Full push; left twice: 98%; then Trigger press: left from 85% is 80%
        tick(&mut o, &mut pads, 0, &[1 << 24 | 5]);
        tick(&mut o, &mut pads, 0, &[1 << 24 | 6]);
        tick(&mut o, &mut pads, 0, &[]);
        tick(&mut o, &mut pads, 0, &[1 << 24 | 6]);
        tick(&mut o, &mut pads, 0, &[1 << 24 | 5]);
        tick(&mut o, &mut pads, 0, &[1 << 24 | 6]);
        tick(&mut o, &mut pads, 0, &[]);
        let ini = std::fs::read_to_string(dir.join("controllers.ini")).unwrap();
        assert!(ini.contains("stick_deadzone = 0.25") && ini.contains("stick_radius = 0.98") && ini.contains("trigger_threshold = 0.80"), "{ini}");
        // the sticks never navigate the view (they are what it shows); B is back, the overlay stays open
        tick(&mut o, &mut pads, 0, &[1 << 24 | 2]);
        assert!(o.open && o.controls.view.is_none());
        tick(&mut o, &mut pads, 0, &[]);
        // the gamepad: A on the "A" row, then East pressed on the pad (after everything was let go)
        o.row = o.rows().iter().position(|r| r.key == format!("{}0", cp::BIND)).unwrap();
        tick(&mut o, &mut pads, PAD_BUTTON_A, &[]);
        assert!(o.listening().is_some());
        tick(&mut o, &mut pads, 0, &[]);
        let mut held = xbox.clone();
        held.buttons.insert(NativeButton::East);
        gp[1] = Some(held);
        pads.gamepads = GamepadSource::Fixed(gp.clone());
        pads.read(&mut st);
        tick(&mut o, &mut pads, 0, &[]);
        assert!(o.listening().is_none());
        pads.read(&mut st);
        assert_eq!(st[1].button, PAD_BUTTON_A, "East is A now, through the Xbox profile");
        let ini = std::fs::read_to_string(dir.join("controllers.ini")).unwrap();
        assert!(ini.contains("[profile xinput]") && ini.contains("east:a"), "{ini}");
        // a GameCube controller: an input check only (no settings, no bindings)
        assert!(o.step_row(cp::DEVICE, -1));
        let ch = o.take_changes();
        cp::tick(&mut o, &mut pads, &idle, &ch);
        assert_eq!(o.controls.device, Some(melee_platform::controls::Device::GameCube));
        assert!(o.rows().iter().any(|r| r.key == cp::LIVE));
        assert!(!o.rows().iter().any(|r| r.key.starts_with(cp::BIND) || [cp::RESET, cp::CALIB, cp::REMAP, cp::DEADZONE].contains(&r.key.as_str())));
        let before = std::fs::read_to_string(dir.join("controllers.ini")).unwrap();
        o.row = o.rows().iter().position(|r| r.key == cp::LIVE).unwrap();
        tick(&mut o, &mut pads, PAD_BUTTON_A, &[]);
        for k in [7, 6, 4, 1] {
            tick(&mut o, &mut pads, 0, &[1 << 24 | k]);
        }
        assert_eq!(std::fs::read_to_string(dir.join("controllers.ini")).unwrap(), before, "the input check sets nothing");
        tick(&mut o, &mut pads, 0, &[1 << 24 | 2]);
        assert!(o.controls.view.is_none());
        // the keyboard: right on its "A" row picks the next key; a press-to-bind takes the key pressed
        assert!(o.step_row(cp::DEVICE, -1));
        let ch = o.take_changes();
        cp::tick(&mut o, &mut pads, &idle, &ch);
        assert_eq!(o.controls.device, Some(melee_platform::controls::Device::Keyboard));
        o.row = o.rows().iter().position(|r| r.key == format!("{}2", cp::BIND)).unwrap();
        tick(&mut o, &mut pads, PAD_BUTTON_A, &[]);
        pads.ui_key_pressed = Some(KeyCode::KeyM);
        tick(&mut o, &mut pads, 0, &[]);
        assert_eq!(pads.keyboard[0].buttons.iter().find(|b| b.1 == PAD_BUTTON_X).map(|b| b.0), Some(KeyCode::KeyM));
        assert_eq!(pads.ui_key_pressed, Some(KeyCode::KeyM), "held on, it does not repeat into the pads");
        let ps = std::fs::read_to_string(dir.join("port-settings.ini")).unwrap();
        assert!(ps.contains("key_X 77") && ps.contains("key_A 32"), "{ps}");
        // no keyboard table yet (the settings window, a pad-script run): the page starts from the default layout, so one
        // binding keeps every other key
        pads.keyboard[0] = KeyboardBindings::default();
        let _ = std::fs::remove_file(dir.join("port-settings.ini"));
        o.controls.dirty = true;
        cp::tick(&mut o, &mut pads, &idle, &[]);
        assert_eq!(o.row_state(&format!("{}1", cp::BIND)).map(|r| r.1), Some("160".into()), "B: Left Shift (VK 0xA0)");
        assert!(o.step_row(&format!("{}2", cp::BIND), 1));
        let ch = o.take_changes();
        cp::tick(&mut o, &mut pads, &idle, &ch);
        let ps = std::fs::read_to_string(dir.join("port-settings.ini")).unwrap();
        assert!(ps.contains("key_A 32") && ps.contains("key_B 160") && ps.contains("key_X 71") && ps.contains("key_Y 70"), "{ps}");
        assert!(pads.keyboard[0].buttons.contains(&(KeyCode::Space, PAD_BUTTON_A)));
        // Escape cancels a press-to-bind
        tick(&mut o, &mut pads, PAD_BUTTON_A, &[]);
        assert!(o.listening().is_some());
        tick(&mut o, &mut pads, 0, &[1 << 24 | 2]);
        assert!(o.listening().is_none() && o.open);
        // rumble off: the pads and the launcher's key
        assert!(o.step_row(cp::RUMBLE, 1));
        let ch = o.take_changes();
        cp::tick(&mut o, &mut pads, &idle, &ch);
        assert!(!pads.rumble);
        assert!(std::fs::read_to_string(dir.join("port-settings.ini")).unwrap().contains("rumble 0"));
        // Recalibrate keeps the page open (the settings window would end on a close) and says how it went
        o.row = o.rows().iter().position(|r| r.key == cp::RECAL).unwrap();
        tick(&mut o, &mut pads, PAD_BUTTON_A, &[]);
        assert!(o.open);
        tick(&mut o, &mut pads, 0, &[]);
        assert_eq!(o.notice.as_ref().map(|n| n.0.as_str()), Some("No adapter"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Calibrate stick and Remap all on a fixed DualShock 4 on port 1 (files in a temp folder): the guided steps write
    /// the measured deadzone and full push; the remap pass asks each button in turn and binds what was pressed.
    #[test]
    fn controls_page_calibrates_and_remaps() {
        use crate::controls_page as cp;
        use crate::controls_view::{Step, View};
        use melee_platform::aurora::{NativeButton, RawGamepad};
        use melee_platform::pad_read::{GamepadSource, InputMode};
        use melee_platform::profiles::Family;
        use melee_platform::PadSystem;
        let dir = std::env::temp_dir().join(format!("a15b_calib_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = RawGamepad { family: Family::Ds4, name: "Wireless Controller".into(), ..Default::default() };
        let mut pads = PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(Default::default()), None);
        pads.set_ignore_adapter(true);
        let mut o = Overlay::new(40);
        o.save = false;
        o.controls.bindings_file = Some(dir.join("port-settings.ini"));
        o.controls.profiles_file = Some(dir.join("controllers.ini"));
        let idle = [PADStatus::zeroed(); 4];
        // one tick with the pad as `g`: the pads read, the overlay's input (keys), the page
        let step = |o: &mut Overlay, pads: &mut PadSystem, g: &RawGamepad, keys: &[u32]| {
            let mut gp: [Option<RawGamepad>; 4] = Default::default();
            gp[0] = Some(g.clone());
            pads.gamepads = GamepadSource::Fixed(gp);
            let mut l = idle;
            pads.read(&mut l);
            let mut four = l;
            o.input(&l, &mut four, true, false, keys);
            let ch = o.take_changes();
            cp::tick(o, pads, &l, &ch);
        };
        let pose = |x: f32, y: f32| {
            let mut g = base.clone();
            g.left_x = (x * 32767.0) as i16;
            g.left_y = (-y * 32767.0) as i16;
            g
        };
        // at rest the C-stick drifts 0.12 (past the built-in 0.10 C-stick deadzone)
        let rest = |x: f32| {
            let mut g = pose(x, 0.0);
            g.right_x = (0.12 * 32767.0) as i16;
            g
        };
        const A: u32 = 1 << 24 | 1;
        const B: u32 = 1 << 24 | 2;
        o.input(&idle, &mut idle.clone(), true, true, &[]);
        assert!(o.select_page("CONTROLS"));
        step(&mut o, &mut pads, &base, &[]);
        assert_eq!(o.controls.device, Some(cp_device(Family::Ds4)));
        o.row = o.rows().iter().position(|r| r.key == cp::CALIB).unwrap();
        step(&mut o, &mut pads, &base, &[A]);
        let at = |o: &Overlay| match &o.controls.view {
            Some(View::Calib(c)) => Some(c.step),
            _ => None,
        };
        assert_eq!(at(&o), Some(Step::Rest));
        // rest: a little drift; a stick moved during it starts the rest again, B too
        step(&mut o, &mut pads, &rest(0.05), &[A]);
        step(&mut o, &mut pads, &pose(0.8, 0.0), &[]);
        assert_eq!(at(&o), Some(Step::Rest));
        step(&mut o, &mut pads, &rest(0.05), &[A]);
        step(&mut o, &mut pads, &rest(0.05), &[B]);
        assert_eq!(at(&o), Some(Step::Rest));
        step(&mut o, &mut pads, &rest(0.05), &[A]);
        for _ in 0..crate::controls_view::SETTLE_TICKS {
            step(&mut o, &mut pads, &rest(0.05), &[]);
        }
        assert_eq!(at(&o), Some(Step::Dir(0)));
        // up: the wrong way is refused, then the right one taken; B steps back, A takes it again
        step(&mut o, &mut pads, &pose(0.9, 0.0), &[A]);
        assert_eq!(at(&o), Some(Step::Dir(0)));
        assert_eq!(o.notice.as_ref().map(|n| n.0.as_str()), Some("That's not Up"));
        step(&mut o, &mut pads, &pose(0.0, 0.95), &[A]);
        assert_eq!(at(&o), Some(Step::Dir(1)));
        step(&mut o, &mut pads, &base, &[B]);
        assert_eq!(at(&o), Some(Step::Dir(0)));
        for (i, d) in melee_platform::controls::DIRECTIONS.iter().enumerate() {
            // down-left is worn: 0.84
            let m = if i == 5 { 0.84 } else { 0.97 };
            step(&mut o, &mut pads, &pose(d.1 * m, d.2 * m), &[A]);
        }
        assert_eq!(at(&o), Some(Step::Rim));
        // the rim (down-left worn there too): half of it is not enough; B steps back to the last direction
        let rim = |a: f32| {
            let m = if melee_platform::controls::sector(a.sin(), a.cos(), 16) == 10 { 0.84 } else { 0.96 };
            pose(a.sin() * m, a.cos() * m)
        };
        for t in 0..8 {
            step(&mut o, &mut pads, &rim(t as f32 / 16.0 * std::f32::consts::TAU), &[]);
        }
        step(&mut o, &mut pads, &base, &[A]);
        assert_eq!(at(&o), Some(Step::Rim));
        step(&mut o, &mut pads, &base, &[B]);
        assert_eq!(at(&o), Some(Step::Dir(7)));
        step(&mut o, &mut pads, &pose(-0.68, 0.68), &[A]);
        for t in 0..32 {
            step(&mut o, &mut pads, &rim((t as f32 + 0.5) / 32.0 * std::f32::consts::TAU), &[]);
        }
        step(&mut o, &mut pads, &base, &[A]);
        let Some(Step::Done(r)) = at(&o) else { panic!("{:?}", at(&o)) };
        assert_eq!((r.deadzone, r.radius, r.c_deadzone, r.weakest.0), (8, 81, 15, 5));
        // B: the rim again; Start leaves without writing
        step(&mut o, &mut pads, &base, &[B]);
        assert_eq!(at(&o), Some(Step::Rim));
        o.controls.view = Some(View::calib());
        let mut l = idle;
        l[0].button = PAD_BUTTON_START;
        o.input(&l, &mut l.clone(), true, false, &[]);
        cp::tick(&mut o, &mut pads, &l, &[]);
        assert!(o.controls.view.is_none() && o.open);
        assert!(!dir.join("controllers.ini").exists());
        // the whole run again, then A saves into the family's section (the C-stick deadzone raised to the drift's
        // 15%), and the live view opens
        o.controls.view = Some(View::calib());
        step(&mut o, &mut pads, &rest(0.05), &[A]);
        for _ in 0..crate::controls_view::SETTLE_TICKS {
            step(&mut o, &mut pads, &rest(0.05), &[]);
        }
        for (i, d) in melee_platform::controls::DIRECTIONS.iter().enumerate() {
            let m = if i == 5 { 0.84 } else { 0.97 };
            step(&mut o, &mut pads, &pose(d.1 * m, d.2 * m), &[A]);
        }
        for t in 0..32 {
            step(&mut o, &mut pads, &rim((t as f32 + 0.5) / 32.0 * std::f32::consts::TAU), &[]);
        }
        step(&mut o, &mut pads, &base, &[A]);
        step(&mut o, &mut pads, &base, &[A]);
        assert!(matches!(o.controls.view, Some(View::Live(_))));
        let ini = std::fs::read_to_string(dir.join("controllers.ini")).unwrap();
        assert!(ini.contains("[profile ds4]") && ini.contains("stick_deadzone = 0.08") && ini.contains("stick_radius = 0.81") && ini.contains("cstick_deadzone = 0.15"), "{ini}");
        // in the live view the stick being shown never moves the selection, and the shown pad is masked from the game
        let sel = |o: &Overlay| match &o.controls.view {
            Some(View::Live(v)) => v.sel,
            _ => 99,
        };
        step(&mut o, &mut pads, &pose(0.0, -1.0), &[]);
        step(&mut o, &mut pads, &pose(0.0, -1.0), &[]);
        assert_eq!(sel(&o), 0);
        let mut l = idle;
        pads.gamepads = GamepadSource::Fixed([Some(pose(0.0, -1.0)), None, None, None]);
        pads.read(&mut l);
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        assert!(l[0].stickY < 0 && four[0].stickY == 0 && four[0].err == l[0].err, "port 1 masked while it is shown");
        // closing the overlay closes the view
        o.input(&idle, &mut idle.clone(), true, true, &[]);
        o.input(&idle, &mut idle.clone(), true, false, &[]);
        cp::tick(&mut o, &mut pads, &idle, &[]);
        assert!(!o.open && o.controls.view.is_none());
        o.input(&idle, &mut idle.clone(), true, true, &[]);
        assert!(o.open && o.select_page("CONTROLS"));
        // Remap all: A on it, then each button in turn (let go between); Square for A, Cross for B ...
        step(&mut o, &mut pads, &base, &[]);
        o.row = o.rows().iter().position(|r| r.key == cp::REMAP).unwrap();
        step(&mut o, &mut pads, &base, &[A]);
        step(&mut o, &mut pads, &base, &[]);
        assert_eq!(o.listening(), Some(format!("{}0", cp::BIND).as_str()));
        assert!(cp::remap_prompt(&o.controls, o.listening()).is_some_and(|p| p.contains("1 of 12") && p.contains("press A")));
        let press = |b: NativeButton| {
            let mut g = base.clone();
            g.buttons.insert(b);
            g
        };
        for b in [NativeButton::West, NativeButton::South] {
            step(&mut o, &mut pads, &base, &[]);
            step(&mut o, &mut pads, &press(b), &[]);
            step(&mut o, &mut pads, &base, &[]);
        }
        assert_eq!(o.listening(), Some(format!("{}2", cp::BIND).as_str()), "X is asked for next");
        // a time out skips X; a second one in a row stops the pass (a pad has no Escape)
        for _ in 0..cp::LISTEN_TICKS + 2 {
            step(&mut o, &mut pads, &base, &[]);
        }
        assert_eq!(o.listening(), Some(format!("{}3", cp::BIND).as_str()), "skipped to Y");
        for _ in 0..cp::LISTEN_TICKS + 2 {
            step(&mut o, &mut pads, &base, &[]);
        }
        assert!(o.listening().is_none());
        assert_eq!(o.notice.as_ref().map(|n| n.0.as_str()), Some("Remap stopped"));
        // Escape stops it too: what was bound stays
        o.row = o.rows().iter().position(|r| r.key == cp::REMAP).unwrap();
        step(&mut o, &mut pads, &base, &[A]);
        step(&mut o, &mut pads, &base, &[]);
        assert_eq!(o.listening(), Some(format!("{}0", cp::BIND).as_str()));
        step(&mut o, &mut pads, &base, &[B]);
        step(&mut o, &mut pads, &base, &[]);
        assert!(o.listening().is_none());
        assert_eq!(o.notice.as_ref().map(|n| n.0.as_str()), Some("Remap stopped"));
        let mut st = idle;
        pads.gamepads = GamepadSource::Fixed([Some(press(NativeButton::West)), None, None, None]);
        pads.read(&mut st);
        assert_eq!(st[0].button, PAD_BUTTON_A, "Square is A now");
        pads.gamepads = GamepadSource::Fixed([Some(press(NativeButton::South)), None, None, None]);
        pads.read(&mut st);
        assert_eq!(st[0].button, PAD_BUTTON_B, "Cross is B");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The CONTROLS page's device is masked from the game while a view, a press-to-bind or Remap all reads it, also
    /// when it is not the port that opened the overlay; other ports pass; its held buttons stay from the game after
    /// it is let go; the port pick skips a slot the GC adapter took over and follows the pad in use; the GC check sits
    /// on the port that opened it and leaves on that port's B only; nothing opens during an online fight; a
    /// hand-written section name in other case is the family's own.
    #[test]
    fn controls_page_masks_its_device() {
        use crate::controls_page as cp;
        use crate::controls_view::{device_port, View};
        use melee_platform::aurora::{NativeButton, RawGamepad};
        use melee_platform::controls::Device;
        use melee_platform::pad_read::{GamepadSource, InputMode, MASK_FULL, MASK_PENDING};
        use melee_platform::profiles::Family;
        use melee_platform::{PadSystem, Source};
        let dir = std::env::temp_dir().join(format!("a15b_mask_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xbox = RawGamepad { family: Family::XInput, name: "Xbox".into(), ..Default::default() };
        let mut pads = PadSystem::build(InputMode::Devices, None, GamepadSource::Fixed(Default::default()), None);
        pads.set_ignore_adapter(true);
        let mut o = Overlay::new(40);
        o.save = false;
        o.controls.bindings_file = Some(dir.join("port-settings.ini"));
        o.controls.profiles_file = Some(dir.join("controllers.ini"));
        // one tick: the Xbox on port 2 as `g` (port 1 another Xbox at rest, holding nothing), keys; returns what the game
        // got and the overlay's mask
        let step = |o: &mut Overlay, pads: &mut PadSystem, g: &RawGamepad, keys: &[u32]| {
            pads.gamepads = GamepadSource::Fixed([Some(xbox.clone()), Some(g.clone()), None, None]);
            let mut l = [PADStatus::zeroed(); 4];
            pads.read(&mut l);
            let mut four = l;
            o.input(&l, &mut four, true, false, keys);
            let ch = o.take_changes();
            cp::tick(o, pads, &l, &ch);
            (l, four, o.masked.map(|m| m & !MASK_PENDING))
        };
        let press = |b: NativeButton| {
            let mut g = xbox.clone();
            g.buttons.insert(b);
            g
        };
        const A: u32 = 1 << 24 | 1;
        // opened by port 4 (no controller there): the Xbox pads are not its owner
        o.input(&[PADStatus::zeroed(); 4], &mut [PADStatus::zeroed(); 4], true, true, &[]);
        o.owner = Some(3);
        assert!(o.select_page("CONTROLS"));
        step(&mut o, &mut pads, &xbox, &[]);
        assert_eq!(o.controls.device, Some(Device::Pad(Family::XInput)));
        // the port pick: both Xbox pads idle -> the first; the second in use -> it; a slot the adapter took -> skipped
        assert_eq!(device_port(&pads, Device::Pad(Family::XInput), None, None), Some(0));
        step(&mut o, &mut pads, &press(NativeButton::North), &[]);
        assert_eq!(device_port(&pads, Device::Pad(Family::XInput), None, None), Some(1), "a first pick: the pad in use");
        assert_eq!(device_port(&pads, Device::Pad(Family::XInput), None, Some(0)), Some(0), "or the overlay's owner");
        assert_eq!(device_port(&pads, Device::Pad(Family::XInput), Some(0), None), Some(0), "once picked it stays (player 2 pressing)");
        let keep = pads.sources;
        pads.sources[1] = Source::Adapter;
        assert_eq!(device_port(&pads, Device::Pad(Family::XInput), Some(1), None), None, "port 2 is the adapter's now: nobody takes its place");
        assert_eq!(device_port(&pads, Device::Pad(Family::XInput), None, None), Some(0), "a new pick finds port 1");
        pads.sources[0] = Source::Adapter;
        assert_eq!(device_port(&pads, Device::Pad(Family::XInput), None, None), None);
        pads.sources = keep;
        // a press-to-bind on A, the keyboard driving: the Xbox in use (port 2) is masked while it listens; port 1 passes
        step(&mut o, &mut pads, &xbox, &[]);
        o.row = o.rows().iter().position(|r| r.key == format!("{}0", cp::BIND)).unwrap();
        step(&mut o, &mut pads, &xbox, &[A]);
        assert!(o.listening().is_some());
        o.controls.view_port = Some(1);
        step(&mut o, &mut pads, &xbox, &[]);
        let (l, four, m) = step(&mut o, &mut pads, &xbox, &[]);
        assert_eq!((o.controls.mask_port, m), (Some(1), [0, MASK_FULL, 0, MASK_FULL]), "the device and the owner; port 1 passes");
        assert_eq!(four[0].err, l[0].err);
        // the answer (East) held over the end: neutral while it listens, then kept from the game until released
        let (_, four, _) = step(&mut o, &mut pads, &press(NativeButton::East), &[]);
        assert!(o.listening().is_none());
        assert_eq!(four[1].button, 0);
        for _ in 0..3 {
            let (l, four, _) = step(&mut o, &mut pads, &press(NativeButton::East), &[]);
            assert!(l[1].button != 0 && four[1].button == 0, "the held answer never reaches the game");
        }
        step(&mut o, &mut pads, &xbox, &[]);
        let (l, four, m) = step(&mut o, &mut pads, &press(NativeButton::East), &[]);
        assert_eq!((four[1].button, m[1]), (l[1].button, 0), "released, then a new press is the game's");
        // F1 closes the overlay while a press-to-bind reads port 2 (not the owner): port 2 is neutral on that tick and
        // its held buttons stay from the game after
        step(&mut o, &mut pads, &xbox, &[]);
        o.row = o.rows().iter().position(|r| r.key == format!("{}1", cp::BIND)).unwrap();
        step(&mut o, &mut pads, &xbox, &[A]);
        o.controls.view_port = Some(1);
        step(&mut o, &mut pads, &xbox, &[]);
        step(&mut o, &mut pads, &xbox, &[]);
        assert_eq!(o.controls.mask_port, Some(1));
        pads.gamepads = GamepadSource::Fixed([Some(xbox.clone()), Some(press(NativeButton::North)), None, None]);
        let mut l = [PADStatus::zeroed(); 4];
        pads.read(&mut l);
        let mut four = l;
        o.input(&l, &mut four, true, true, &[]);
        assert!(!o.open);
        assert!(l[1].button != 0 && four[1].button == 0 && o.masked[1] == MASK_FULL, "closing tick: the device is neutral");
        let ch = o.take_changes();
        cp::tick(&mut o, &mut pads, &l, &ch);
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        assert_eq!(four[1].button, 0, "held over the close: kept");
        // open again from the keyboard, port 4 the owner as before
        o.input(&[PADStatus::zeroed(); 4], &mut [PADStatus::zeroed(); 4], true, true, &[]);
        o.input(&[PADStatus::zeroed(); 4], &mut [PADStatus::zeroed(); 4], true, false, &[]);
        o.owner = Some(3);
        assert!(o.open && o.select_page("CONTROLS"));
        // Remap all: masked between its rows too
        step(&mut o, &mut pads, &xbox, &[]);
        o.row = o.rows().iter().position(|r| r.key == cp::REMAP).unwrap();
        step(&mut o, &mut pads, &xbox, &[A]);
        for _ in 0..3 {
            let (_, _, m) = step(&mut o, &mut pads, &xbox, &[]);
            let d = o.controls.mask_port.expect("remap all reads a device");
            assert_eq!(m[d], MASK_FULL);
        }
        step(&mut o, &mut pads, &xbox, &[1 << 24 | 2]);
        step(&mut o, &mut pads, &xbox, &[]);
        // the view's pad unplugged: the view ends (no other pad of the family takes it)
        o.row = o.rows().iter().position(|r| r.key == cp::LIVE).unwrap();
        step(&mut o, &mut pads, &xbox, &[A]);
        step(&mut o, &mut pads, &xbox, &[]);
        let vp = o.controls.view_port.expect("the view reads a port");
        assert!(matches!(o.controls.view, Some(View::Live(_))));
        let mut gp: [Option<RawGamepad>; 4] = [Some(xbox.clone()), Some(xbox.clone()), None, None];
        gp[vp] = None;
        pads.gamepads = GamepadSource::Fixed(gp);
        let mut l = [PADStatus::zeroed(); 4];
        pads.read(&mut l);
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        cp::tick(&mut o, &mut pads, &l, &[]);
        assert!(o.controls.view.is_none() && o.controls.mask_port.is_none());
        assert_eq!(o.notice.as_ref().map(|n| n.0.as_str()), Some(cp::GONE_NOTICE));
        step(&mut o, &mut pads, &xbox, &[]);
        // an online fight: nothing opens, and a view open when one starts closes
        o.controls.online_fight = true;
        o.row = o.rows().iter().position(|r| r.key == cp::LIVE).unwrap();
        step(&mut o, &mut pads, &xbox, &[A]);
        assert!(o.controls.view.is_none());
        assert_eq!(o.notice.as_ref().map(|n| n.0.as_str()), Some(cp::FIGHT_NOTICE));
        o.controls.online_fight = false;
        step(&mut o, &mut pads, &xbox, &[A]);
        assert!(matches!(o.controls.view, Some(View::Live(_))));
        o.controls.online_fight = true;
        step(&mut o, &mut pads, &xbox, &[]);
        assert!(o.controls.view.is_none());
        // in a fight a port row moves no pad
        let prefs = pads.port_prefs.clone();
        assert!(o.step_row("pad_port1", 1));
        step(&mut o, &mut pads, &xbox, &[]);
        assert_eq!(pads.port_prefs, prefs);
        // in a fight a row edit writes nothing, and a press-to-bind is cancelled without masking the pad in use
        let before = std::fs::read_to_string(dir.join("controllers.ini")).ok();
        assert!(o.step_row(&format!("{}2", cp::BIND), 1));
        step(&mut o, &mut pads, &xbox, &[]);
        assert_eq!(std::fs::read_to_string(dir.join("controllers.ini")).ok(), before);
        o.row = o.rows().iter().position(|r| r.key == format!("{}0", cp::BIND)).unwrap();
        step(&mut o, &mut pads, &press(NativeButton::North), &[A]);
        let (_, _, m) = step(&mut o, &mut pads, &press(NativeButton::North), &[]);
        assert!(o.listening().is_none() && o.controls.mask_port.is_none());
        assert_eq!((m[0], m[1]), (0, 0), "the fighting pads are never masked");
        o.controls.online_fight = false;
        // a section written by hand as [profile XInput]: the family's own (no "other profile" refusal)
        std::fs::write(dir.join("controllers.ini"), "[profile XInput]\nmatch = xinput\nstick_deadzone = 0.20\n").unwrap();
        assert!(o.controls.own_profile(Family::XInput).is_some_and(|p| (p.stick_deadzone - 0.2).abs() < 1e-6));
        pads.profiles = Some(melee_platform::profiles::ProfileSet::parse_own(&std::fs::read_to_string(dir.join("controllers.ini")).unwrap()));
        let snap = crate::controls_view::take_snap(&pads, &[PADStatus::zeroed(); 4], Device::Pad(Family::XInput), None, None);
        assert!(!snap.other_profile);
        // the GC check: two adapter ports (1 and 3); opened by port 3, it shows port 3 and leaves on port 3's B only
        let mut o = Overlay::new(40);
        o.save = false;
        o.controls.device = Some(Device::GameCube);
        let gc = |b0: u16, b2: u16| {
            let mut l = [PADStatus::zeroed(); 4];
            l[0].button = b0;
            l[2].button = b2;
            l[1].err = melee_platform::pad::PAD_ERR_NO_CONTROLLER;
            l
        };
        let tick_gc = |o: &mut Overlay, pads: &mut PadSystem, l: [PADStatus; 4], keys: &[u32]| {
            pads.sources = [Source::Adapter, Source::None, Source::Adapter, Source::None];
            let mut four = l;
            o.input(&l, &mut four, true, false, keys);
            let ch = o.take_changes();
            cp::tick(o, pads, &l, &ch);
            four
        };
        tick_gc(&mut o, &mut pads, gc(0, PAD_BUTTON_DOWN), &[]);
        tick_gc(&mut o, &mut pads, gc(0, PAD_BUTTON_DOWN | PAD_BUTTON_START), &[]);
        assert_eq!(o.owner, Some(2));
        assert!(o.select_page("CONTROLS"));
        tick_gc(&mut o, &mut pads, gc(0, 0), &[]);
        o.row = o.rows().iter().position(|r| r.key == cp::LIVE).unwrap();
        tick_gc(&mut o, &mut pads, gc(0, PAD_BUTTON_A), &[]);
        tick_gc(&mut o, &mut pads, gc(0, 0), &[]);
        assert_eq!(o.controls.snap.and_then(|s| s.port), Some(2), "the port that opened it");
        for _ in 0..70 {
            let four = tick_gc(&mut o, &mut pads, gc(PAD_BUTTON_B, 0), &[]);
            assert_eq!(four[0].button, PAD_BUTTON_B, "port 1 is not the checked port: its B is the game's");
        }
        assert!(o.controls.view.is_some(), "port 1's B does not leave the check");
        for _ in 0..61 {
            tick_gc(&mut o, &mut pads, gc(0, PAD_BUTTON_B), &[]);
        }
        assert!(o.controls.view.is_none(), "port 3's B held a second does");
        // port 3's controller unplugged mid-check: the check ends; port 1 is never taken
        tick_gc(&mut o, &mut pads, gc(0, 0), &[]);
        o.row = o.rows().iter().position(|r| r.key == cp::LIVE).unwrap();
        tick_gc(&mut o, &mut pads, gc(0, PAD_BUTTON_A), &[]);
        tick_gc(&mut o, &mut pads, gc(0, 0), &[]);
        assert!(o.controls.view.is_some());
        let mut l = gc(0, 0);
        l[2].err = melee_platform::pad::PAD_ERR_NO_CONTROLLER;
        pads.sources = [Source::Adapter, Source::None, Source::None, Source::None];
        let mut four = l;
        o.input(&l, &mut four, true, false, &[]);
        cp::tick(&mut o, &mut pads, &l, &[]);
        assert!(o.controls.view.is_none() && o.controls.mask_port.is_none());
        assert_eq!(o.notice.as_ref().map(|n| n.0.as_str()), Some(cp::GONE_NOTICE));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn cp_device(f: melee_platform::profiles::Family) -> melee_platform::controls::Device {
        melee_platform::controls::Device::Pad(f)
    }
}
