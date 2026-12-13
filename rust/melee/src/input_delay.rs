//! Offline input delay (practice parity with netplay): the local pads reach the game `n` frames late, as with a
//! netplay input delay of `n`. `--input-delay N`, else `input_delay=N` in settings.cfg / `MELEE_INPUT_DELAY=N`
//! (0..=8, default 0 = off). Only during a match; the menus are not delayed. The game sees ordinary (late) pads:
//! a recorded replay holds what the game saw and replays identically. Off (0), the pads pass through untouched.
use melee_types::PADStatus;
use std::collections::VecDeque;

pub struct DelayLine {
    pub frames: usize,
    q: VecDeque<[PADStatus; 4]>,
}

impl DelayLine {
    pub fn new(frames: usize) -> Self {
        DelayLine { frames: frames.min(8), q: VecDeque::new() }
    }

    /// From the command line (`--input-delay N`), else the settings / environment.
    pub fn from_args(args: &[String]) -> Self {
        let a = args.iter().position(|a| a == "--input-delay").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<i64>().ok());
        let n = a.unwrap_or_else(|| crate::cfg::open().get_int("input_delay", 0) as i64);
        DelayLine::new(n.clamp(0, 8) as usize)
    }

    /// This frame's pads: `pads` from `frames` calls ago while `active` (neutral, same connection state, until the
    /// line fills); `pads` themselves when inactive (the line is emptied, so the next match starts from neutral).
    pub fn apply(&mut self, pads: [PADStatus; 4], active: bool) -> [PADStatus; 4] {
        if self.frames == 0 || !active {
            self.q.clear();
            return pads;
        }
        if self.q.is_empty() {
            let mut n = pads;
            for p in n.iter_mut() {
                let err = p.err;
                *p = PADStatus::zeroed();
                p.err = err;
            }
            for _ in 0..self.frames {
                self.q.push_back(n);
            }
        }
        self.q.push_back(pads);
        self.q.pop_front().unwrap()
    }

    /// A UI took these ports this tick (pad_read::UiMask values: MASK_FULL, or the buttons it swallows): the input
    /// already queued for them is masked the same way, so what was read while a menu held a port (the settings
    /// overlay reads the live pad; this queue holds it until `frames` ticks later) never reaches the match after the
    /// menu closes.
    pub fn mask_queued(&mut self, mask: &[u32; 4]) {
        for e in self.q.iter_mut() {
            for (p, &m) in mask.iter().enumerate() {
                if m != 0 {
                    melee_platform::pad_read::apply_mask(&mut e[p], m);
                }
            }
        }
    }
}

/// What the UIs took from each port this tick, for (the offline delay queue, the early-input sampler), as UiMask values
/// (melee_platform::pad_read). A replay feed: nothing (it is never masked). A link confirmation or screen: every port
/// whole, else the buttons its answer still holds; the settings overlay's [`crate::settings_overlay::Overlay::masked`]
/// (these two read the live pads, so their masks reach the queue too). A gd-ui capture (`PresHost::port_masks` and the
/// buttons held from its release) and chat's typing port go to the sampler only: they read the delayed pads
/// themselves, so masking the queue would leave them reading neutral, and what they consume is already theirs.
pub fn compose_masks(feed: bool, link_owns: bool, link_swallow: [u16; 4], overlay: [u32; 4], ui: [u32; 4], chat: [bool; 4]) -> ([u32; 4], [u32; 4]) {
    use melee_platform::pad_read::{merge_mask, MASK_FULL};
    if feed {
        return ([0; 4], [0; 4]);
    }
    let q: [u32; 4] = std::array::from_fn(|p| {
        let link = if link_owns { MASK_FULL } else { link_swallow[p] as u32 };
        merge_mask(link, overlay[p])
    });
    let s = std::array::from_fn(|p| if chat[p] { MASK_FULL } else { merge_mask(q[p], ui[p]) });
    (q, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_by_n() {
        let mut d = DelayLine::new(2);
        let mk = |b: u16| {
            let mut p = [PADStatus::zeroed(); 4];
            p[0].button = b;
            p
        };
        assert_eq!(d.apply(mk(1), true)[0].button, 0);
        assert_eq!(d.apply(mk(2), true)[0].button, 0);
        assert_eq!(d.apply(mk(3), true)[0].button, 1);
        assert_eq!(d.apply(mk(4), false)[0].button, 4);
        let mut z = DelayLine::new(0);
        assert_eq!(z.apply(mk(5), true)[0].button, 5);
    }

    /// With a delay of 3 the settings overlay opened from port 1 (masked each tick it is open) and closed with B
    /// (masked on the closing tick, B swallowed while held): what was pressed in the menu, the closing B included,
    /// never comes out of the line afterwards; port 2's input keeps flowing, delayed.
    #[test]
    fn a_menu_mask_reaches_the_queued_input() {
        use melee_platform::pad_read::MASK_FULL;
        use melee_platform::pad::{PAD_BUTTON_A, PAD_BUTTON_B};
        let mut d = DelayLine::new(3);
        let mk = |b0: u16, b1: u16, x0: i8| {
            let mut p = [PADStatus::zeroed(); 4];
            p[0].button = b0;
            p[0].stickX = x0;
            p[1].button = b1;
            p
        };
        let mut out = Vec::new();
        // gameplay, then the menu: A presses and a stick sweep on port 1, the closing B held over the close
        let ticks: [([PADStatus; 4], [u32; 4]); 9] = [
            (mk(0, 1, 0), [0; 4]),
            (mk(PAD_BUTTON_A, 2, 90), [MASK_FULL, 0, 0, 0]),
            (mk(0, 3, -90), [MASK_FULL, 0, 0, 0]),
            (mk(PAD_BUTTON_A, 4, 60), [MASK_FULL, 0, 0, 0]),
            (mk(PAD_BUTTON_B, 5, 0), [MASK_FULL, 0, 0, 0]),
            (mk(PAD_BUTTON_B, 6, 0), [PAD_BUTTON_B as u32, 0, 0, 0]),
            (mk(0, 7, 0), [0; 4]),
            (mk(0, 8, 0), [0; 4]),
            (mk(0, 9, 0), [0; 4]),
        ];
        for (pads, mask) in ticks {
            let mut o = d.apply(pads, true);
            // the overlay masks this tick's output the same way, then the queue
            for p in 0..4 {
                melee_platform::pad_read::apply_mask(&mut o[p], mask[p]);
            }
            d.mask_queued(&mask);
            out.push(o);
        }
        for (t, o) in out.iter().enumerate() {
            assert!(o[0].button == 0 && o[0].stickX == 0, "tick {t}: port 1 got {:#x} / {}", o[0].button, o[0].stickX);
        }
        let p2: Vec<u16> = out.iter().map(|o| o[1].button).collect();
        assert_eq!(p2, vec![0, 0, 0, 1, 2, 3, 4, 5, 6], "port 2 delayed by 3, unmasked");
    }

    #[test]
    fn the_masks_compose() {
        use melee_platform::pad_read::{apply_mask, merge_mask, MASK_ANALOG, MASK_FULL, MASK_KEEP_X};
        use melee_platform::pad::{PAD_BUTTON_A, PAD_BUTTON_B, PAD_BUTTON_START};
        let z = [0u32; 4];
        // a replay feed: nothing, whatever the UIs did
        assert_eq!(compose_masks(true, true, [1; 4], [MASK_FULL; 4], [MASK_FULL; 4], [true; 4]), (z, z));
        // a link prompt: every port whole
        assert_eq!(compose_masks(false, true, [0; 4], z, z, [false; 4]).0, [MASK_FULL; 4]);
        // its held answer, the overlay's port, a gd-ui capture passing Start and the stick's X, chat's port
        let gdui = (!(PAD_BUTTON_START as u32) & 0xFFFF) | MASK_ANALOG | MASK_KEEP_X;
        let (q, s) = compose_masks(false, false, [PAD_BUTTON_A, 0, 0, 0], [0, MASK_FULL, 0, 0], [0, 0, gdui, 0], [false, false, false, true]);
        assert_eq!(q, [PAD_BUTTON_A as u32, MASK_FULL, 0, 0], "gd-ui and chat read the delayed pads: not the queue");
        assert_eq!(s, [PAD_BUTTON_A as u32, MASK_FULL, gdui, MASK_FULL], "the sampler gets every mask");
        assert_eq!(merge_mask(PAD_BUTTON_A as u32, PAD_BUTTON_B as u32), (PAD_BUTTON_A | PAD_BUTTON_B) as u32);
        assert_eq!(merge_mask(gdui, gdui), gdui, "both keep the stick's X");
        let mut p = PADStatus::zeroed();
        (p.button, p.stickX, p.stickY, p.triggerLeft) = (PAD_BUTTON_START | PAD_BUTTON_B, 40, 50, 60);
        apply_mask(&mut p, gdui);
        assert_eq!((p.button, p.stickX, p.stickY, p.triggerLeft), (PAD_BUTTON_START, 40, 0, 0), "the gd-ui pass bits survive");
        // the stick's X is kept only while nothing else takes it
        assert_eq!(merge_mask(gdui, MASK_FULL) & MASK_KEEP_X, 0);
        assert_eq!(merge_mask(gdui, PAD_BUTTON_A as u32) & MASK_KEEP_X, MASK_KEEP_X);
    }
}
