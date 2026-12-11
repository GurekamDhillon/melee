//! Proximity voice chat, the game's side (Hero's Melee Unlocked: `source_host.cpp`'s voice block, `pc_settings.cpp`'s
//! settings keys; GPL-2.0-or-later, ported with his permission): wires `melee_voice` to the match link
//! (`melee_net::voice`) and to the audio output (`melee_audio::output::POST_MIX`), keeps the settings in settings.cfg,
//! and once per tick hands it the push to talk, the mute key and where the fighters are.
//!
//! Sim safety: everything here is read-only on the game. The fighters' positions are read after the tick's pads are
//! read and before anything is simulated; nothing is written to game memory, the pads the game gets, the rollback
//! session, checksums or replays. Voice frames travel beside the pads on the link and are never part of the game.
//!
//! Settings (settings.cfg, Hero's key names): `voice_enabled` (off), `voice_muted`, `voice_mode` (0 push to talk, 1
//! open mic), `voice_device`, `voice_gain` (100), `voice_threshold` (35), `voice_volume` (100), `voice_range` (260),
//! `voice_dpad_down` (1), `voice_key` (a key name, none by default), `voice_mute_key` (F5).

use melee_platform::PadSystem;
use melee_types::PADStatus;
use melee_voice::Vec2;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use winit::keyboard::KeyCode;

/// The bottom-left notice while the easy mute is on (Hero's words; without the key when it is not F5).
pub const MUTED_NOTICE: &str = "Voice chat muted (F5)";
pub const MUTED_NOTICE_NO_KEY: &str = "Voice chat muted";

/// The notice to show now: muted in a voice session (empty: none).
pub fn notice() -> &'static str {
    let s = melee_voice::settings();
    if !(s.enabled && s.muted && melee_voice::session_active()) {
        return "";
    }
    if keys().1 == Some(KeyCode::F5) { MUTED_NOTICE } else { MUTED_NOTICE_NO_KEY }
}

static INIT: std::sync::Once = std::sync::Once::new();

/// Once at start: the link's sink, the output's post mix, the saved settings.
pub fn init() {
    INIT.call_once(|| {
        melee_net::voice::set_sink(|player, sequence, flags, opus| melee_voice::receive(player as usize, sequence, flags, opus));
        let _ = melee_audio::output::POST_MIX.set(|out, rate, master| {
            if melee_voice::anything_to_mix() {
                melee_voice::mix(out, rate, master);
            }
        });
        melee_voice::configure(load());
    });
}

fn int(s: &mut melee_data::settings::Settings, k: &str, d: i32) -> i32 {
    s.get_int(k, d)
}

/// The voice settings from settings.cfg (an environment `MELEE_VOICE_*` wins, as for every setting).
pub fn load() -> melee_voice::Settings {
    let mut s = crate::cfg::open();
    let s = &mut s;
    let d = melee_voice::Settings::default();
    melee_voice::Settings {
        enabled: int(s, "voice_enabled", 0) != 0,
        muted: int(s, "voice_muted", 0) != 0,
        mode: int(s, "voice_mode", d.mode),
        device: s.str_or("voice_device", ""),
        gain: int(s, "voice_gain", d.gain),
        threshold: int(s, "voice_threshold", d.threshold),
        volume: int(s, "voice_volume", d.volume),
        range: int(s, "voice_range", d.range),
        dpad_down: int(s, "voice_dpad_down", 1) != 0,
    }
    .clamped()
}

/// Write one voice setting (`key` without the `voice_` prefix) and apply it at once (a change to who may talk applies
/// from the next match, as Hero's: the build message is sent when a link comes up).
pub fn save(key: &str, value: &str) {
    let full = format!("voice_{key}");
    let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
    s.set_str(&full, value);
    eprintln!("voice: {full} = {value}");
    melee_voice::configure(load());
    if key == "key" || key == "mute_key" {
        keys_reload();
    }
}

/// A live change from the settings overlay. True when it was voice chat's (the overlay saved it to settings.cfg
/// already, except the microphone test and the per-player mutes, which are this run's only).
pub fn apply(key: &str, value: &str) -> bool {
    let on = value == "1";
    if key == crate::settings_overlay::VOICE_TEST {
        init();
        melee_voice::set_monitor(on && melee_voice::settings().enabled);
        eprintln!("voice: test microphone {}", if melee_voice::monitor() { "on" } else { "off" });
    } else if let Some(p) = key.strip_prefix(crate::settings_overlay::VOICE_MUTE_PLAYER).and_then(|p| p.parse::<usize>().ok()) {
        melee_voice::set_player_muted(p, on);
        eprintln!("voice: player {} {}", p + 1, if on { "muted" } else { "unmuted" });
    } else if key.starts_with("voice_") {
        init();
        melee_voice::configure(load());
        keys_reload();
        if !melee_voice::settings().enabled {
            melee_voice::set_monitor(false);
        }
        melee_voice::capture::wake();
        eprintln!("voice: {key} = {value}");
    } else {
        return false;
    }
    true
}

// ---- keys -----------------------------------------------------------------------------------------------------------

/// The keys a player may bind (push to talk, mute), by the names settings.cfg keeps.
pub const KEYS: &[KeyCode] = &[
    KeyCode::F1, KeyCode::F2, KeyCode::F3, KeyCode::F4, KeyCode::F5, KeyCode::F6, KeyCode::F7, KeyCode::F8, KeyCode::F9, KeyCode::F10,
    KeyCode::F11, KeyCode::F12, KeyCode::KeyA, KeyCode::KeyB, KeyCode::KeyC, KeyCode::KeyD, KeyCode::KeyE, KeyCode::KeyF, KeyCode::KeyG,
    KeyCode::KeyH, KeyCode::KeyI, KeyCode::KeyJ, KeyCode::KeyK, KeyCode::KeyL, KeyCode::KeyM, KeyCode::KeyN, KeyCode::KeyO, KeyCode::KeyP,
    KeyCode::KeyQ, KeyCode::KeyR, KeyCode::KeyS, KeyCode::KeyT, KeyCode::KeyU, KeyCode::KeyV, KeyCode::KeyW, KeyCode::KeyX, KeyCode::KeyY,
    KeyCode::KeyZ, KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6,
    KeyCode::Digit7, KeyCode::Digit8, KeyCode::Digit9, KeyCode::Space, KeyCode::Tab, KeyCode::CapsLock, KeyCode::Backquote,
    KeyCode::ShiftLeft, KeyCode::ShiftRight, KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft, KeyCode::AltRight,
];

/// A key's settings name ("F5", "KeyV").
pub fn key_name(k: KeyCode) -> String {
    format!("{k:?}")
}
/// The key a settings name stands for (None: none, or a name this build does not know).
pub fn key_named(name: &str) -> Option<KeyCode> {
    let n = name.trim();
    KEYS.iter().copied().find(|k| key_name(*k).eq_ignore_ascii_case(n))
}
/// A key's name on screen ("F5", "V", "Left Shift").
pub fn key_label(k: Option<KeyCode>) -> String {
    let Some(k) = k else { return "None".into() };
    let n = key_name(k);
    if let Some(c) = n.strip_prefix("Key").or_else(|| n.strip_prefix("Digit")) {
        return c.into();
    }
    match k {
        KeyCode::ShiftLeft => "Left Shift".into(),
        KeyCode::ShiftRight => "Right Shift".into(),
        KeyCode::ControlLeft => "Left Ctrl".into(),
        KeyCode::ControlRight => "Right Ctrl".into(),
        KeyCode::AltLeft => "Left Alt".into(),
        KeyCode::AltRight => "Right Alt".into(),
        KeyCode::CapsLock => "Caps Lock".into(),
        KeyCode::Backquote => "`".into(),
        _ => n,
    }
}

struct Keys {
    talk: Option<KeyCode>,
    mute: Option<KeyCode>,
}
static KEYS_NOW: Mutex<Option<Keys>> = Mutex::new(None);
fn keys_reload() {
    let mut s = crate::cfg::open();
    let talk = key_named(&s.str_or("voice_key", ""));
    let mute_name = s.str_or("voice_mute_key", "F5");
    let mute = if mute_name.eq_ignore_ascii_case("none") { None } else { key_named(&mute_name) };
    *KEYS_NOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(Keys { talk, mute });
}
/// The push to talk key and the mute key now.
pub fn keys() -> (Option<KeyCode>, Option<KeyCode>) {
    let mut g = KEYS_NOW.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        drop(g);
        keys_reload();
        g = KEYS_NOW.lock().unwrap_or_else(|e| e.into_inner());
    }
    g.as_ref().map_or((None, None), |k| (k.talk, k.mute))
}

// ---- each tick ------------------------------------------------------------------------------------------------------

static MUTE_WAS: AtomicBool = AtomicBool::new(false);
static MUTE_SEEN: AtomicU32 = AtomicU32::new(0);
static SESSION_WAS: AtomicBool = AtomicBool::new(false);

/// The mute key is voice chat's while a voice session runs (the practice overlays' F5 then waits: practice.rs).
pub fn owns_key(k: KeyCode) -> bool {
    melee_voice::session_active() && keys().1 == Some(k)
}

/// Each tick on the game thread, after the pads are read (`live`: this tick's controllers, before any replay feed or
/// mask). `in_match`: an online match's fight is on screen (fighters to place); else the menus, every voice centred.
pub fn tick(pads: &PadSystem, live: &[PADStatus; 4], in_match: bool) {
    init();
    let session = melee_voice::session_active();
    if session != SESSION_WAS.swap(session, Ordering::Relaxed) {
        eprintln!("voice: session {} (port {})", if session { "on" } else { "off" }, melee_voice::local_player() + 1);
        melee_voice::capture::wake();
        if !session {
            for p in 0..melee_voice::PLAYERS {
                melee_voice::set_player_muted(p, false);
            }
            melee_voice::forget_players();
        }
    }
    if !session {
        melee_voice::capture::set_pad_talk(false);
        melee_voice::capture::set_key_talk(false);
        return;
    }
    // push to talk: D-pad Down held on any controller (menus and matches), or the key while the window has focus
    let dpad = live.iter().any(|p| p.err == 0 && p.button & melee_platform::pad::PAD_BUTTON_DOWN != 0);
    melee_voice::capture::set_pad_talk(dpad);
    let (talk_key, mute_key) = keys();
    let down = |k: Option<KeyCode>| k.is_some_and(|k| pads.focused && pads.keys_down.contains(&k));
    melee_voice::capture::set_key_talk(down(talk_key));
    let m = down(mute_key);
    if m && !MUTE_WAS.swap(true, Ordering::Relaxed) {
        melee_voice::toggle_mute();
        eprintln!("voice: {} by its key", if melee_voice::settings().muted { "muted" } else { "unmuted" });
    } else if !m {
        MUTE_WAS.store(false, Ordering::Relaxed);
    }
    let mut seen = MUTE_SEEN.load(Ordering::Relaxed);
    if melee_voice::mute_changed_since(&mut seen) {
        MUTE_SEEN.store(seen, Ordering::Relaxed);
        // saved off the game thread: a key press in a fight never waits on the disk
        let v = if melee_voice::settings().muted { "1" } else { "0" };
        let _ = std::thread::Builder::new().name("voice mute save".into()).spawn(move || {
            let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
            s.set_str("voice_muted", v);
        });
    }
    // the scene: each fighter this game simulates, read only
    let me = melee_voice::local_player();
    let mut at = [Vec2::default(); 4];
    let mut present = 0u32;
    if in_match {
        for (slot, v) in at.iter_mut().enumerate() {
            if let Some((x, y)) = fighter_pos(slot as i32) {
                *v = Vec2 { x, y };
                present |= 1 << slot;
            }
        }
    }
    melee_voice::set_scene(in_match && present != 0, &at, present, me);
    trace(in_match, &at, present, me);
}

/// Where the fighter in player slot `slot` stands (None: no fighter there). Read only.
fn fighter_pos(slot: i32) -> Option<(f32, f32)> {
    unsafe {
        let g = melee_fighter::player::get_entity(slot);
        if g.is_null() || (*g).user_data.is_null() {
            return None;
        }
        let fp = &*((*g).user_data as *const melee_types::Fighter);
        let (x, y) = (fp.cur_pos.x, fp.cur_pos.y);
        (x.is_finite() && y.is_finite()).then_some((x, y))
    }
}

/// Tests (Hero's `MELEE_TEST_VOICE_TRACE=<csv>`): each match frame, every other fighter's position against this
/// player's, the volume and pan the placement gives it, and whether its voice plays now.
fn trace(in_match: bool, at: &[Vec2; 4], present: u32, me: i32) {
    static FILE: Mutex<Option<Option<std::io::BufWriter<std::fs::File>>>> = Mutex::new(None);
    static FRAME: AtomicU32 = AtomicU32::new(0);
    let mut g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let f = std::env::var("MELEE_TEST_VOICE_TRACE").ok().filter(|p| !p.is_empty()).and_then(|p| std::fs::File::create(p).ok()).map(|f| {
            let mut w = std::io::BufWriter::new(f);
            let _ = std::io::Write::write_all(&mut w, b"frame,me,other,my_x,my_y,x,y,volume,pan,talking,unix_ms\n");
            w
        });
        *g = Some(f);
    }
    let Some(Some(w)) = g.as_mut() else { return };
    if !in_match || !(0..4).contains(&me) || present & (1 << me) == 0 {
        return;
    }
    let n = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
    let range = melee_voice::settings().range as f32;
    for p in 0..4usize {
        if p as i32 == me || present & (1 << p) == 0 {
            continue;
        }
        let pl = melee_voice::scene::place(at[me as usize], at[p], range);
        let line = format!(
            "{n},{me},{p},{:.2},{:.2},{:.2},{:.2},{:.4},{:.4},{},{}\n",
            at[me as usize].x, at[me as usize].y, at[p].x, at[p].y, pl.volume, pl.pan, melee_voice::talking(p) as u8,
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
        );
        let _ = std::io::Write::write_all(w, line.as_bytes());
        if n % 60 == 0 {
            let _ = std::io::Write::flush(w);
        }
    }
}

/// The online select's YouGame side offers voice on its new link while the player has voice chat on (Hero: the
/// voice bit is sent only in a YouGame match while its player has it on). Never called for a Slippi link.
pub fn offer(cl: &mut melee_net::slippi::Client) {
    init();
    let on = melee_voice::settings().enabled;
    cl.set_voice_offer(on);
    eprintln!("voice: {} on this YouGame link", if on { "offered" } else { "not offered (voice chat is off)" });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_round_trip() {
        for k in KEYS {
            assert_eq!(key_named(&key_name(*k)), Some(*k));
        }
        assert_eq!(key_named("f5"), Some(KeyCode::F5));
        assert_eq!(key_named(""), None);
        assert_eq!(key_label(Some(KeyCode::KeyV)), "V");
        assert_eq!(key_label(None), "None");
    }
}
