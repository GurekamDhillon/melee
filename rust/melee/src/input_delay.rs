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
}
