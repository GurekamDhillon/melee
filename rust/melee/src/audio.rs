//! Audio of the live game (`melee play`): the sound stack of `melee_audio` booted from the disc, the
//! 5 ms AX frames fed to the output device once per tick, and the sounds each scene of the C game
//! makes, taken from the C sources (`gm_Scene_Title_*`, `mnMain`, `mnCharSel`, `mnStageSel`, `gmVs`,
//! `ifStatus`, `gmResult`) with their `lbAudioAx_*` arguments.
//!
//! What is driven here is what the stand-in scenes of `play.rs` stand for: the menus' cursor and
//! confirm sounds, the menu music, the character announcer and voice on a pick, the VS scene's bank
//! loads and stage music, the Ready/Go/TIME!/GAME! announcer, the five-second timer ticks, the
//! pause duck, and the winner's theme. The fighters' own sounds come through the `lbAudioAx` hooks
//! (`install_audio`), as in `golden --audio`.

use melee_audio::sim;

/// `gmMainLib_8015ECB0` after `gmMainLib_8015ECBC` with nothing unlocked: menu01.hps.
const MENU_BGM: i32 = 0x34;

/// Latency bookkeeping per stretch of fight or menu time: the ring's segment taken at each change, logged, and summed
/// per kind for the run's summary line; and how long the out-of-fight floor took to drain once a fight began.
#[derive(Default)]
struct Segments {
    fight: Option<bool>,
    since: Option<std::time::Instant>,
    drained: bool,
    /// [outside, fight]: (sum of means x samples, samples, min, max) in ms
    kind: [(f64, u64, f64, f64); 2],
}

pub struct Audio {
    /// The device / wall-clock frame driver; None when headless.
    out: Option<sim::Output>,
    pub dev_open: bool,
    /// Headless: the DSP runs on the virtual 10-per-3-frames clock and the mix is kept here
    /// (s16 stereo, 160 frames per 5 ms sub-frame) for `--audio-wav`.
    pub capture: Option<Vec<i16>>,
    /// Ticks until the controller indicator's sound after an unpause (`un_802FDA78` plays menu
    /// sound 4 two frames after `gm_801A10FC` shows it; the C trace of a pause shows it at
    /// RESUME + 2 frames and never at the pause).
    resume_cd: u8,
    /// Between `match_start` and `match_leave`: leaving twice (the clock running out, then the
    /// results scene) must not repeat the C's one-time kill-all.
    in_match: std::cell::Cell<bool>,
    /// The pause duck is on (a leave from the pause screen undoes it; a normal leave does not).
    ducked: std::cell::Cell<bool>,
    /// MELEE_AUDIO_DBG: the underrun count last reported.
    last_underruns: u32,
    /// Output latency per scene kind (fight / outside fights), see `set_fight`.
    seg: Segments,
}

impl Drop for Audio {
    fn drop(&mut self) {
        eprintln!("play: {}", self.summary());
        // MELEE_AUDIO_CAPTURE_WAV=<file>: a headless run's capture written when the sound closes (a netplay run ends
        // before `--audio-wav` is written; the rollback audio check, tools/rust-port/netplay/audio_clicks.py)
        if let (Some(p), Some(c)) = (std::env::var_os("MELEE_AUDIO_CAPTURE_WAV"), self.capture.as_ref()) {
            let p = p.to_string_lossy().into_owned();
            match crate::write_wav(&p, c) {
                Ok(()) => eprintln!("play: audio capture of {} sub-frames written to {p}", c.len() / 320),
                Err(e) => eprintln!("play: {p}: {e}"),
            }
        }
    }
}

/// CharacterKind of the roster's fighter files.
pub fn ckind_of(name: &str) -> i32 {
    (match name {
        "falcon" => melee_types::CKind_Captain,
        "fox" => melee_types::CKind_Fox,
        "falco" => melee_types::CKind_Falco,
        "marth" => melee_types::CKind_Mars,
        "sheik" => melee_types::CKind_Seak,
        "peach" => melee_types::CKind_Peach,
        "samus" => melee_types::CKind_Samus,
        _ => melee_types::CKind_Captain,
    }) as i32
}

/// `(StageKind, GroundKind)` of a stage file, for the bank loads and the stage's echo.
pub fn stage_kinds(file: &str) -> (i32, i32) {
    match file {
        "GrNLa.dat" => (0x20, melee_types::Gr_Kind_Last as i32),
        "GrNBa.dat" => (0x1F, melee_types::Gr_Kind_Battle as i32),
        "GrGr.dat" => (0x11, melee_types::Gr_Kind_Greens as i32),
        _ => (8, melee_types::Gr_Kind_Story as i32),
    }
}

/// `gm_80168C5C`: the announcer's call for a character name (retail table).
fn name_call(ckind: i32) -> Option<i32> {
    Some(match ckind {
        0 => 0x7C830, 1 => 0x7C831, 2 => 0x7C835, 3 => 0x7C83A, 4 => 0x7C83F, 5 => 0x7C840,
        6 => 0x7C842, 7 => 0x7C844, 8 => 0x7C845, 9 => 0x7C846, 10 => 0x7C848, 11 => 0x7C84A,
        12 => 0x7C84B, 13 => 0x7C84D, 14 => 0x7C83B, 15 => 0x7C83D, 16 => 0x7C84E, 17 => 0x7C84F,
        19 => 0x7C850, 18 => 0x7C851, 20 => 0x7C834, 21 => 0x7C843, 22 => 0x7C832, 23 => 0x7C83C,
        24 => 0x7C84C, 25 => 0x7C836, 26 => 0x7C849, 29 => 0x7C838,
        _ => return None,
    })
}

/// The CSS icon's voice (`CSSIcon.sfx`, the 7th field of the icon rows) for the roster.
fn css_voice(ckind: i32) -> Option<i32> {
    Some(match ckind {
        0 => 0xC2,  // Captain Falcon
        2 => 0xC7,  // Fox
        20 => 0xC6, // Falco
        12 => 0xD1, // Peach
        16 => 0xD5, // Samus
        9 => 0xCE,  // Marth
        23 => 0xDA, // Roy
        19 => 0xD6, // Sheik (the Zelda icon)
        _ => return None,
    })
}

/// `ckind_victory_themes` (gm_1601.c): the BGM id of a character's victory theme.
fn victory_theme(ckind: i32) -> i32 {
    match ckind {
        2 | 20 => 0x10,
        12 => 0x16,
        16 => 0x19,
        9 | 23 => 0xE,
        19 => 0x15,
        _ => 0x11,
    }
}

/// `lbl_803D5630`: the last-five-seconds calls, indexed by the seconds left.
const TIMER_TICKS: [i32; 6] = [-1, 0x7C858, 0x7C862, 0x7C85F, 0x7C854, 0x7C853];

/// `lbAudioAx_80026F2C(flags)`, `8002702C(2, mask)`, `80027168()`: the bank request a scene makes.
fn request_banks(flags: u32, mask: u64) {
    sim::with(|s| {
        s.lb_audio_ax_80026f2c(flags);
        s.lb_audio_ax_8002702c(2, mask);
        s.lb_audio_ax_80027168();
    });
}

/// settings.cfg `music` / `sfx` (0..100, default 100; `MELEE_MUSIC` / `MELEE_SFX` win) into the mixer. Host settings:
/// they scale the voices' output only, so a golden / hash run at the defaults is the C mix bit for bit.
pub fn apply_mix_settings() {
    let mut s = crate::cfg::open();
    let (m, x) = (s.get_int("music", 100).clamp(0, 100), s.get_int("sfx", 100).clamp(0, 100));
    melee_audio::ax::set_music_volume(m);
    melee_audio::ax::set_sfx_volume(x);
    if m != 100 || x != 100 {
        eprintln!("audio: music {m}%, sfx {x}% (master volume and the host page gain multiply on top)");
    }
}

/// The output device the launcher's port-settings.ini names (`audio_device`, a WASAPI endpoint id), looked up once. None:
/// the system default, also for an id we cannot find (a log line either way).
fn launcher_device() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let find = || {
        let id = std::env::var("MELEE_AUDIO_DEVICE_ID").ok().filter(|v| !v.trim().is_empty())?;
        let names = melee_audio::output::list_devices();
        let (name, why) = melee_platform::audio_endpoint::choose_device(&id, &names, &melee_platform::audio_endpoint::friendly_name);
        eprintln!("audio: {why}");
        name
    };
    NAME.get_or_init(find).clone()
}

/// settings.cfg `audio_device` (Hero's key; a device name, empty = the system default, which is a pick too), else what
/// `launcher` says.
fn device(cfg: &mut melee_data::settings::Settings, launcher: impl FnOnce() -> Option<String>) -> Option<String> {
    match cfg.get_str("audio_device", 4096, None) {
        (true, name) => Some(String::from_utf8_lossy(&name).into_owned()).filter(|n| !n.is_empty()),
        _ => launcher(),
    }
}

/// The output device by name (None: the system default), as the game opens it and "Output device" shows it.
pub fn output_device() -> Option<String> {
    device(&mut crate::cfg::open(), launcher_device)
}

/// The output-driver settings: the environment, plus [`output_device`] and the AUDIO page's `audio_mode` /
/// `audio_buffer_ms` (`MELEE_AUDIO_MODE` / `MELEE_AUDIO_BUFFER_MS` win, as every key's environment does). Read once at
/// boot: a change applies on the next launch, as in Hero's settings page.
fn driver_config() -> melee_audio::output::DriverConfig {
    let mut cfg = melee_audio::output::DriverConfig::from_lookup(false, &audio_lookup);
    cfg.device_name = cfg.device_name.or_else(output_device);
    cfg
}

#[cfg(test)]
mod tests {
    /// The launcher's device plays until the player picked one in the game.
    #[test]
    fn the_players_output_device_wins() {
        let p = std::env::temp_dir().join(format!("audio_device_{}.cfg", std::process::id()));
        let plays = |saved: &str| {
            std::fs::write(&p, saved).unwrap();
            super::device(&mut melee_data::settings::Settings::with_env(&p, Box::new(|_| None)), || Some("Launcher's".into()))
        };
        assert_eq!(plays("music=80\n").as_deref(), Some("Launcher's"));
        assert_eq!(plays("audio_device=Headset\n").as_deref(), Some("Headset"));
        assert_eq!(plays("audio_device=\n"), None);
        let _ = std::fs::remove_file(&p);
    }
}

/// A driver setting by its environment name: the two the AUDIO page saves from settings.cfg (the environment first:
/// cfg.rs), the rest from the environment only.
fn audio_lookup(k: &str) -> Option<String> {
    match k {
        "MELEE_AUDIO_MODE" => crate::cfg::text("audio_mode"),
        "MELEE_AUDIO_BUFFER_MS" => crate::cfg::text("audio_buffer_ms"),
        _ => std::env::var(k).ok(),
    }
}

/// The output devices, in the log (names only; the chosen one marked).
fn log_devices(chosen: Option<&str>) {
    let list = melee_audio::output::list_devices();
    let dflt = melee_audio::output::default_device();
    eprintln!("audio: {} output device(s); using {}", list.len(), chosen.filter(|c| !c.is_empty()).unwrap_or("the system default"));
    for (i, d) in list.iter().enumerate() {
        let mark = if chosen == Some(d.as_str()) { " [chosen]" } else if dflt.as_deref() == Some(d.as_str()) { " [default]" } else { "" };
        eprintln!("audio:   device {i}: {d}{mark}");
    }
}

/// The mix goes to the host (core v1.1 `audio_out`) instead of an output device of our own.
pub static HOST_MIX: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl Audio {
    /// Boot the sound from the disc and open the output. `Err` leaves the game silent.
    pub fn boot(iso: &str, headless: bool) -> Result<Audio, String> {
        crate::engine_audio::boot_sound(iso, false)?;
        apply_mix_settings();
        // the device / mixer allocations are the harness's, never the game arena's (melee_audio::output::HOST_HEAP)
        crate::engine_audio::host_heap_switch();
        // a core v1.1 host plays the mix: it is captured per tick and handed over (corev1.rs), no device of our own
        if headless || HOST_MIX.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(Audio { out: None, dev_open: false, capture: Some(Vec::new()), resume_cd: 0, in_match: false.into(), ducked: false.into(), last_underruns: 0, seg: Default::default() });
        }
        // MELEE_AUDIO_DEVICE_DUMP (voice chat tests): the output path runs as with a device, but the "device" is a thread
        // writing what it would play to a file; no real device is opened or listed, so a hidden run may use it
        if std::env::var_os("MELEE_AUDIO_DEVICE_DUMP").is_some_and(|v| !v.is_empty()) {
            let out = sim::Output::new(driver_config());
            return Ok(Audio { out: Some(out), dev_open: false, capture: None, resume_cd: 0, in_match: false.into(), ducked: false.into(), last_underruns: 0, seg: Default::default() });
        }
        // MELEE_WINDOW_HIDDEN: an agent's hidden run opens no device (the mix still runs, uncaptured). With
        // MELEE_AUDIO_DUMP it still runs the frame driver, deviceless (the WAV capture, the mixer gain log lines).
        if melee_platform::window_hidden() && std::env::var_os("MELEE_AUDIO_DUMP").is_some_and(|v| !v.is_empty()) {
            let mut cfg = driver_config();
            cfg.device = false;
            log_devices(cfg.device_name.as_deref());
            let out = sim::Output::new(cfg);
            return Ok(Audio { out: Some(out), dev_open: false, capture: None, resume_cd: 0, in_match: false.into(), ducked: false.into(), last_underruns: 0, seg: Default::default() });
        }
        // MELEE_AUDIO_HIDDEN_DEVICE=1: a hidden run that opens the real device anyway (latency/underrun measurements;
        // keep MELEE_VOLUME low)
        if melee_platform::window_hidden() && std::env::var_os("MELEE_AUDIO_HIDDEN_DEVICE").is_none_or(|v| v != "1") {
            return Ok(Audio { out: None, dev_open: false, capture: None, resume_cd: 0, in_match: false.into(), ducked: false.into(), last_underruns: 0, seg: Default::default() });
        }
        let cfg = driver_config();
        log_devices(cfg.device_name.as_deref());
        let out = sim::Output::new(cfg);
        Ok(Audio { out: Some(out), dev_open: false, capture: None, resume_cd: 0, in_match: false.into(), ducked: false.into(), last_underruns: 0, seg: Default::default() })
    }

    /// Once per video frame: the game's own per-frame audio (`lbAudioAx_80027DF8`), then the 5 ms
    /// frames the device is owed.
    pub fn tick(&mut self) {
        // MELEE_AUDIO_DBG: a gap between two ticks longer than the ring's cushion is an underrun on a real device
        // (the producer runs only here, on the game thread); logged with or without a device.
        if std::env::var_os("MELEE_AUDIO_DBG").is_some() {
            thread_local!(static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) });
            let now = std::time::Instant::now();
            if let Some(t) = LAST.with(|l| l.replace(Some(now))) {
                let ms = now.duration_since(t).as_millis();
                if ms >= 40 {
                    eprintln!("audio: game thread gap {ms} ms between audio ticks");
                }
            }
        }
        crate::engine_audio::petey_music(); // the live path (the golden one runs it from dsp_frame)
        // an engine scene runs `lbAudioAx_80027DF8` itself (gmscene's loop); the stand-in scenes get it here
        if !crate::engine_audio::take_frame_ran() {
            sim::game_frame();
        }
        match (&mut self.out, &mut self.capture) {
            (Some(o), _) => {
                o.tick();
                self.dev_open = o.driver.device_open();
                if std::env::var_os("MELEE_AUDIO_DBG").is_some() {
                    use std::sync::atomic::Ordering::Relaxed;
                    let u = o.driver.ring.underruns.load(Relaxed);
                    if u != self.last_underruns {
                        eprintln!("audio: +{} underrun frames (ring {} frames)", u - self.last_underruns, o.driver.ring.len());
                        self.last_underruns = u;
                    }
                }
            }
            (None, Some(c)) => {
                // The capture is the harness's (it outlives rollback loads), but a rollback run ticks the audio inside
                // the game scope: grown there it moved into the arena, a load then gave its block back to the game, and
                // the next growth freed memory the game was using (decoded archive objects; a reclaim later called a
                // null `free`, net.md). The mix itself is game state (arena); only the capture grows on the system heap.
                let mut frame = Vec::new();
                sim::virtual_frame_into(&mut frame);
                let scoped = melee_engine::arena::active();
                melee_engine::arena::set_active(false);
                c.extend_from_slice(&frame);
                melee_engine::arena::set_active(scoped);
                assert!(c.is_empty() || !melee_engine::arena::contains(c.as_ptr() as *const u8), "audio capture in the game arena");
            }
            (None, None) => {
                sim::virtual_frame();
            }
        }
        if self.resume_cd > 0 {
            self.resume_cd -= 1;
            if self.resume_cd == 0 {
                self.menu(4);
            }
        }
    }

    /// The master volume (0..100) now: the device's gain, else the configured one (headless).
    pub fn volume(&mut self) -> i32 {
        match self.out.as_mut() {
            Some(o) => o.driver.volume(),
            None => melee_audio::output::load_volume(),
        }
    }

    /// Live master volume (the settings overlay). Output side only: the mix the game makes is untouched.
    pub fn set_volume(&mut self, percent: i32) {
        if let Some(o) = self.out.as_mut() {
            o.driver.set_volume_live(percent);
        }
    }

    /// Live music volume (0..100; settings `music`, Hero's "Music" slider): the HPS stream voices only.
    pub fn set_music(&mut self, percent: i32) {
        melee_audio::ax::set_music_volume(percent);
    }

    /// Live SFX volume (0..100; settings `sfx`): every voice but the music stream.
    pub fn set_sfx(&mut self, percent: i32) {
        melee_audio::ax::set_sfx_volume(percent);
    }

    /// A handle for the headless `golden` run, which owns the DSP clock itself.
    pub fn detached() -> Audio {
        Audio { out: None, dev_open: false, capture: None, resume_cd: 0, in_match: true.into(), ducked: false.into(), last_underruns: 0, seg: Default::default() }
    }
    /// The pause itself: duck, the pause sound.
    pub fn pause_start(&self) {
        self.ducked.set(true);
        sim::set_pause_duck(true);
        self.menu(5);
    }
    pub fn pause_end(&self) {
        self.ducked.set(false);
        sim::set_pause_duck(false);
    }
    /// The controller indicator's sound, two frames after the resume.
    pub fn pause_resume_sound(&self) {
        self.menu(4);
    }

    /// One line for the end of a run: where the sound went and how the device coped.
    pub fn summary(&self) -> String {
        use std::sync::atomic::Ordering::Relaxed;
        match (&self.out, &self.capture) {
            (Some(o), _) => {
                let l = o.driver.ring.latency();
                format!(
                    "audio: device {}, {} underrun frames in {} events, {} overruns, output latency mean {:.1} ms (min {:.1}, max {:.1}){}, cushion {} ms{}",
                    if o.driver.device_open() { "open" } else { "not open (silent)" },
                    o.driver.ring.underruns.load(Relaxed),
                    o.driver.ring.underrun_events.load(Relaxed),
                    o.driver.ring.overruns.load(Relaxed),
                    l.mean_ms,
                    l.min_ms,
                    l.max_ms,
                    self.per_kind(),
                    l.target_ms,
                    if o.driver.cfg.low_latency { ", low-latency mode" } else { "" }
                )
            }
            (None, Some(c)) => format!("audio: captured {} sub-frames, no device", c.len() / 320),
            (None, None) => "audio: virtual clock, no device".into(),
        }
    }

    /// Fight or not, once per tick before `tick`. Outside fights (title, menus, results, the transitions between them)
    /// the game thread blocks on file and sound-bank loads for up to ~100 ms (a YouGame first launch: more), and it is
    /// the ring's only producer: there the ring keeps `LOAD_CUSHION_MS` buffered instead of the low-latency cushion, so
    /// a load never starves the device. In a fight (no loads; the zero-lag gate) the usual cushion applies; the deeper
    /// fill drains by itself, no sample dropped or added, so the mix is the same sample for sample.
    /// Each change ends a latency segment: logged as `audio: latency <kind> ...`, and in a fight the moment the ring is
    /// back at its own cushion (`audio: fight cushion drained ...`).
    pub fn set_fight(&mut self, fight: bool) {
        const LOAD_CUSHION_MS: u32 = 160;
        let Some(o) = self.out.as_ref() else { return };
        let ring = &o.driver.ring;
        if self.seg.fight != Some(fight) {
            let deep = !fight && !o.driver.cfg.low_latency;
            ring.set_floor(if deep { LOAD_CUSHION_MS / 5 } else { 0 });
            let (mean, min, max, n) = ring.segment(true);
            if let (Some(was), Some(t)) = (self.seg.fight, self.seg.since) {
                if n > 0 {
                    eprintln!(
                        "audio: latency {} {:.1} s: mean {mean:.1} ms (min {min:.1}, max {max:.1}), {n} samples",
                        if was { "fight" } else { "outside fights" },
                        t.elapsed().as_secs_f64()
                    );
                    let k = &mut self.seg.kind[was as usize];
                    *k = (k.0 + mean * n as f64, k.1 + n, if k.1 == 0 { min } else { k.2.min(min) }, k.3.max(max));
                }
            }
            self.seg = Segments { fight: Some(fight), since: Some(std::time::Instant::now()), drained: false, kind: self.seg.kind };
        }
        if fight && !self.seg.drained && o.driver.device_open() {
            let buffered = ring.len() / melee_audio::FRAME_SAMPLES as u32;
            if buffered <= ring.target() {
                self.seg.drained = true;
                let ms = self.seg.since.map_or(0, |t| t.elapsed().as_millis());
                eprintln!("audio: fight cushion drained to {} ms in {ms} ms", ring.target() * 5);
            }
        }
    }

    /// Mean output latency in fights and outside them so far (the current segment included), for the summary.
    fn per_kind(&self) -> String {
        let Some(o) = self.out.as_ref() else { return String::new() };
        let mut kind = self.seg.kind;
        if let Some(f) = self.seg.fight {
            let (mean, min, max, n) = o.driver.ring.segment(false);
            if n > 0 {
                let k = &mut kind[f as usize];
                *k = (k.0 + mean * n as f64, k.1 + n, if k.1 == 0 { min } else { k.2.min(min) }, k.3.max(max));
            }
        }
        let one = |k: (f64, u64, f64, f64)| if k.1 == 0 { "-".to_string() } else { format!("{:.1} ms (min {:.1}, max {:.1})", k.0 / k.1 as f64, k.2, k.3) };
        format!("; in fights {}, outside fights {}", one(kind[1]), one(kind[0]))
    }

    /// Device underruns so far (output frames the callback had to fill with silence).
    pub fn underruns(&self) -> u32 {
        self.out.as_ref().map_or(0, |o| o.driver.ring.underruns.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn menu(&self, n: i32) {
        sim::with(|s| s.lb_audio_ax_80024030(n));
    }
    pub fn back(&self) {
        self.menu(0)
    }
    pub fn forward(&self) {
        self.menu(1)
    }
    pub fn moved(&self) {
        self.menu(2)
    }
    /// The refusal sound (mnCharSel / mnStageSel play 3 for a pick that is not allowed).
    pub fn denied(&self) {
        self.menu(3)
    }

    /// Every scene start (`lbAudioAx_80028690` from the scene loop).
    pub fn scene_start(&self) {
        sim::scene_init();
    }

    pub fn stop_music(&self) {
        sim::with(|s| s.lb_audio_ax_800236dc());
    }

    pub fn menu_music(&self) {
        sim::play_bgm_id(MENU_BGM);
    }

    /// `gm_Scene_Title_OnEnter`: stop the music, nr_title.
    pub fn title(&self) {
        self.stop_music();
        request_banks((1 << 1) | (1 << 4), 4);
    }

    /// `gm_Scene_Title_OnFrame` on START: the menu banks, then the confirm sound.
    pub fn title_start(&self) {
        sim::with(|s| {
            s.lb_audio_ax_80026f2c(0x1C);
            s.lb_audio_ax_8002702c(0xC, 0);
            s.lb_audio_ax_80027168();
        });
        self.forward();
    }

    /// `mnCharSel_Scene_OnEnter`: nr_select, then the menu music.
    pub fn css(&self) {
        request_banks(0x12, 8);
        self.menu_music();
    }

    /// A fighter chosen on the character select: its icon voice on the per-icon track, then the
    /// announcer's call (`gm_80168C5C`).
    pub fn css_pick(&self, ckind: i32, icon: usize) {
        sim::with(|s| {
            if let Some(v) = css_voice(ckind) {
                s.lb_audio_ax_80023870(v, 0x7F, 0x40, icon as i32 + 0x8A);
            }
            if let Some(c) = name_call(ckind) {
                s.lb_audio_ax_800243f4(c);
            }
        });
    }

    /// The VS scene's audio start (`gm_LoadAnnouncer`, `lbAudioAx_8002785C`, the stage's BGM).
    pub fn match_start(&self, ckinds: &[i32], stkind: i32, grkind: i32, bgm: i32) {
        self.in_match.set(true);
        sim::scene_init();
        sim::load_announcer();
        sim::load_match_banks(ckinds, stkind, grkind);
        sim::play_bgm_id(bgm);
    }

    /// Announcer and timer sounds for the match frame `f` (the sim's `frame` after the step).
    pub fn match_frame(&self, f: i32, go_frame: i32, secs: i32) {
        match_frame_calls(f, go_frame, secs);
    }

    /// `ifStatus_802F6EA4` element 0 (TIME!) or 5 (GAME!): the end-of-match call.
    pub fn match_end_call(&self, timeout: bool) {
        sim::lbaudioax_800237a8(if timeout { 0x7C860 } else { 0x7C855 }, 0x7F, 0x40);
    }

    /// `gmVs` pause: duck the music and sfx, the pause sound.
    pub fn pause(&mut self, on: bool) {
        self.ducked.set(on);
        sim::set_pause_duck(on);
        if on {
            self.menu(5);
        } else {
            self.resume_cd = 2;
        }
    }

    /// Leaving the VS scene (`gmVs` end: `80023694`, `80024C84`).
    pub fn match_leave(&self) {
        if !self.in_match.replace(false) {
            return;
        }
        if self.ducked.replace(false) {
            sim::set_pause_duck(false);
        }
        sim::with(|s| {
            // fn_8016C7F0: AXDriverStop (the music fades out), the key-off, the resets.
            s.lb_audio_ax_800236dc();
            s.lb_audio_ax_80023694();
            s.lb_audio_ax_80024c84();
            // fn_8016C7F0 then lbAudioAx_80024D50: the reset again, with the match-over flag.
            s.lb_audio_ax_80024d50();
        });
    }

    /// The results screen: the winner's theme (none on a draw) and their name called.
    pub fn results(&self, winner: Option<i32>) {
        self.stop_music();
        request_banks(0x12, 0x18);
        if let Some(ck) = winner {
            sim::play_bgm_id(victory_theme(ck));
            sim::with(|s| {
                if let Some(c) = name_call(ck) {
                    s.lb_audio_ax_800243f4(c);
                }
            });
        }
    }
}

/// The announcer and timer calls for the match frame `f` (the sim's `frame` after the step).
/// `go_frame` is the frame the Ready HUD ends on, `secs` the time limit.
pub fn match_frame_calls(f: i32, go_frame: i32, secs: i32) {
    let play = |id: i32| {
        sim::lbaudioax_800237a8(id, 0x7F, 0x40);
    };
    // ifStatus element 3 (Ready, 0x7C85D) plays at its first animation frame, element 4 (Go,
    // 0x7C857) ten frames into its animation, which starts when Ready ends.
    if f == 0 {
        play(0x7C85D);
    }
    if go_frame != i32::MAX && f == go_frame + 10 {
        play(0x7C857);
    }
    // ifTime / gmVs: the last five seconds of the clock call out 5, 4, 3, 2, 1 (the C trace of a
    // one-minute match: 510035, 510036, 510047, 510050, 510040, 200 sub-frames = 60 frames
    // apart, the first 300 frames before the clock ends, TIME! after it).
    let end = clock_end(go_frame, secs);
    let left = end - f;
    if left > 0 && left % 60 == 0 && left <= 300 {
        play(TIMER_TICKS[(left / 60) as usize]);
    }
}

/// The frame the match clock reaches 0 on: it starts when the Go element has played out (the C
/// trace of a one-minute match with Go at frame 84: the clock ends at frame 3724, the sim holds
/// its state from frame 3723 on, and TIME! is called nine frames after the hold).
pub fn clock_end(go_frame: i32, secs: i32) -> i32 {
    if go_frame == i32::MAX { secs * 60 } else { go_frame + 40 + secs * 60 }
}

/// Frames from the sim's last step to the TIME! call.
pub const TIME_CALL_DELAY: i32 = 9;
