//! The host behind the game's own settings pages (`melee_modes::tu::mnsettings`): what the page asks goes to the one
//! settings model (`Overlay`), and the rows it shows come back. A mailbox, as in nucleus_page_host.rs: the page runs
//! inside the game's frame, where the model is out of reach.
use crate::settings_overlay::Overlay;
use melee_engine::arena::SysStatic;
use melee_modes::tu::mnrows::Line;
use melee_modes::tu::mnsettings::{self, set_host, Ask, Host};
use std::sync::Arc;

/// The pages in the menu's order, by the model's names, and the row of SESSION that ends one.
const PAGES: [(&str, &str); 7] = [("VIDEO", ""), ("AUDIO", ""), ("OVERLAYS", ""), ("GAME", "quit"), ("CONTROLS", ""), ("CHAT", ""), ("LADDER", "")];

static MAIL: SysStatic<Mailbox> = SysStatic::new(Mailbox::default);

pub fn init() {
    set_host(Host {
        ask: |a| {
            MAIL.with(|m| {
                if let Ask::Show(_) = a {
                    m.lines = Arc::default(); // the rows of the page before are gone at once
                }
                m.asks.push(a.clone()); // a copy: the page's own strings are in the game's memory
            })
        },
        lines: || MAIL.with(|m| m.lines.clone()),
    });
}

/// After the overlay's own input, before its changes are taken.
pub fn tick(o: &mut Overlay) {
    mnsettings::tick();
    MAIL.with(|m| {
        if m.page.is_some() && !mnsettings::up() {
            m.asks.push(Ask::Show(None)); // B, F1, the end of the scene: whatever closed it
        }
        m.tick(o);
    });
}

#[derive(Default)]
struct Mailbox {
    asks: Vec<Ask>,
    /// The page on screen.
    page: Option<usize>,
    lines: Arc<Vec<Line>>,
}

impl Mailbox {
    fn tick(&mut self, o: &mut Overlay) {
        for a in std::mem::take(&mut self.asks) {
            match a {
                Ask::Show(p) => {
                    self.page = p;
                    o.show(p.map(|i| PAGES[i].0));
                }
                _ if o.open => {} // another pad's press, while one row reads a controller
                Ask::Step(key, d) => _ = o.step_row(&key, d),
                Ask::Press(key, port) => o.press_row(&key, port as usize),
            }
        }
        let Some((page, end)) = self.page.map(|i| PAGES[i]) else { return };
        let mut lines = o.lines(page);
        lines.extend(o.lines("SESSION").into_iter().filter(|l| l.key == end));
        if lines != *self.lines {
            self.lines = Arc::new(lines);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_platform::{controls::Device, profiles::Family};
    use melee_types::PADStatus;

    /// Every key in order.
    const HOMES: [&str; 7] = [
        "aspect fullscreen window vsync fps_cap interp interp_mode video_quality render_scale msaa anisotropy",
        "volume music sfx audio_device audio_mode audio_buffer_ms voice_enabled voice_muted voice_mute_key voice_device voice_mode voice_dpad_down voice_key voice_meter voice_gain voice_threshold voice_test voice_volume voice_range",
        "overlay input_display lcancel_indicator no_screen_shake",
        "skip_intro input_delay online_delay early_inputs skip_results frozen_stages no_wobble ledge_grab_limit link_handler tournament_mode check_updates check_updates_now quit",
        "rumble pad_port1 pad_port2 pad_port3 pad_port4 ctl_poll ctl_recal ctl_device ctl_live ctl_calib ctl_remap ctl_bind_0 ctl_bind_1 ctl_bind_2 ctl_bind_3 ctl_bind_4 ctl_bind_5 ctl_bind_6 ctl_bind_7 ctl_bind_8 ctl_bind_9 ctl_bind_10 ctl_bind_11 ctl_reset",
        "chat_mode chat_time chat_hide_words chat_feed_size chat_feed_pos chat_css_show chat_pad_layout",
        "ladder_account ladder_status save_my_replays",
    ];

    fn keys(lines: &[Line]) -> String {
        let mut k: Vec<&str> = lines.iter().map(|l| &*l.key).collect();
        k.retain(|k| !k.starts_with("portrait_")); // one per folder of pictures
        k.retain(|k| !k.starts_with("skin_")); // until the skins plan's Task 8
        k.join(" ")
    }

    #[test]
    fn every_row_has_a_home() {
        let mut o = Overlay::new(40);
        o.replace_rows("CONTROLS", crate::controls_page::rows_of(Device::Pad(Family::XInput)));
        for (i, home) in HOMES.iter().enumerate() {
            let mut m = Mailbox { asks: vec![Ask::Show(Some(i))], ..Default::default() };
            m.tick(&mut o);
            assert_eq!(keys(&m.lines), *home);
        }
        // the small list has some of these, and the two of the one page that is left
        assert_eq!((o.pages.len(), keys(&o.lines("SESSION")).as_str()), (PAGES.len() + 1, "menu quit"));
    }

    /// Left on a page, and left in the launcher's window by its keys: the same changes, the same text to save.
    #[test]
    fn a_step_from_the_menu_is_the_windows_step() {
        for (page, key) in [(1, "music"), (0, "video_quality"), (0, "msaa"), (0, "fullscreen")] {
            let (mut menu, mut window) = (Overlay::new(40), Overlay::new(40).into_window(Some(PAGES[page].0)));
            (menu.save, window.save) = (false, false);
            Mailbox { asks: vec![Ask::Show(Some(page)), Ask::Step(key.into(), -1)], ..Default::default() }.tick(&mut menu);
            let down = window.lines(PAGES[page].0).iter().position(|l| l.key == key).unwrap();
            for k in std::iter::repeat(5).take(down).chain([6]) {
                window.input(&[PADStatus::zeroed(); 4], &mut [PADStatus::zeroed(); 4], false, false, &[1 << 24 | k]);
            }
            let changes = menu.take_changes();
            assert!(!changes.is_empty() && changes == window.take_changes(), "{key}: {changes:?}");
            assert_eq!(menu.row_state(key), window.row_state(key));
        }
    }

    /// "Window size", above VSync, comes or goes between an ask and its answer.
    #[test]
    fn asks_go_by_key() {
        let mut o = Overlay::new(40);
        o.save = false;
        for (there, ask, want) in [
            (true, Ask::Step("vsync".into(), 1), "vsync"),
            (false, Ask::Step("window".into(), 1), ""),
            (true, Ask::Press("quit".into(), 0), "action:quit"),
        ] {
            o.show_window_row(!there);
            let mut m = Mailbox { asks: vec![Ask::Show(Some(0)), ask], ..Default::default() };
            o.show_window_row(there);
            m.tick(&mut o);
            assert_eq!(o.take_changes().first().map_or("", |c| &c.key), want);
        }
    }
}
