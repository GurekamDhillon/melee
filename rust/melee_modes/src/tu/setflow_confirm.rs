//! The confirm step of the set-flow screens: a move is asked first and sent on the second A (or a double tap).

/// Frames in which a second A counts as the confirm of a move that was not asked yet (the CSS pick lands late).
pub const DOUBLE_TAP_FRAMES: u16 = 8;

/// One screen's confirm state: what is being asked, and the double tap's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Confirm<T: Copy + PartialEq> {
    pub ask: Option<T>,
    /// Frames left in which a further A is the double tap's second press.
    pub a_window: u16,
    /// A further A came inside the window: the next ask sends at once.
    pub a_extra: bool,
}

// by hand: a derive would ask `T: Default`
impl<T: Copy + PartialEq> Default for Confirm<T> {
    fn default() -> Self {
        Confirm { ask: None, a_window: 0, a_extra: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmAct<T> {
    None,
    /// Show the question for this move.
    Ask(T),
    /// The only result that may write a lock-in, a `ProcReq` or `opt_note`.
    Send(T),
    /// The question closes; nothing was sent.
    Cancel,
}

/// One frame of the confirm step (pure). `offer` is what this frame could confirm, `auto_ask` the offer appearing
/// asks by itself (CSS) rather than on A (board).
pub fn confirm_step<T: Copy + PartialEq>(c: &mut Confirm<T>, offer: Option<T>, auto_ask: bool, a: bool, b: bool) -> ConfirmAct<T> {
    if let Some(x) = c.ask {
        if b || offer != Some(x) {
            *c = Confirm::default();
            return ConfirmAct::Cancel;
        }
        if a {
            *c = Confirm::default();
            return ConfirmAct::Send(x);
        }
        return ConfirmAct::None;
    }
    if b {
        c.a_window = 0;
        c.a_extra = false;
        return ConfirmAct::None;
    }
    let in_window = c.a_window > 0;
    c.a_window = c.a_window.saturating_sub(1);
    if a {
        // the double tap is the CSS's only (its pick asks late); on the board a Send always follows a shown Ask
        if in_window && auto_ask {
            c.a_extra = true;
        } else {
            c.a_window = DOUBLE_TAP_FRAMES;
            c.a_extra = false;
        }
    } else if c.a_window == 0 {
        c.a_extra = false;
    }
    match offer {
        Some(x) if auto_ask || a => {
            if c.a_extra {
                *c = Confirm::default();
                ConfirmAct::Send(x)
            } else {
                c.ask = Some(x);
                ConfirmAct::Ask(x)
            }
        }
        _ => ConfirmAct::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T: Copy + PartialEq>(auto_ask: bool, frames: &[(Option<T>, bool, bool)]) -> Vec<ConfirmAct<T>> {
        let mut c = Confirm::<T>::default();
        frames.iter().map(|&(offer, a, b)| confirm_step(&mut c, offer, auto_ask, a, b)).filter(|x| !matches!(x, ConfirmAct::None)).collect()
    }

    fn sends<T: Copy + PartialEq>(v: &[ConfirmAct<T>]) -> usize { v.iter().filter(|x| matches!(x, ConfirmAct::Send(_))).count() }
    #[test] fn first_a_sends_nothing() {
        let v = run(false, &[(Some(31), true, false), (Some(31), false, false), (Some(31), false, false)]);
        assert_eq!(v, [ConfirmAct::Ask(31)]); assert_eq!(sends(&v), 0);
        let css = run(true, &[(None, true, false), (Some(20u8), false, false)]); // the pick's A, then the fighter lands
        assert_eq!(css, [ConfirmAct::Ask(20)]);
    }
    #[test] fn a_then_a_sends_exactly_one() {
        let v = run(false, &[(Some(31), true, false), (Some(31), false, false), (Some(31), true, false), (None, true, false), (None, true, false)]);
        assert_eq!(sends(&v), 1); assert!(v.contains(&ConfirmAct::Send(31)));
    }
    #[test] fn a_then_b_sends_nothing() {
        let v = run(false, &[(Some(31), true, false), (Some(31), false, true), (Some(31), false, false), (Some(31), false, false)]);
        assert_eq!(v, [ConfirmAct::Ask(31), ConfirmAct::Cancel]); assert_eq!(sends(&v), 0);
        let css = run(true, &[(Some(20u8), false, false), (Some(20), false, true), (None, false, false)]);
        assert_eq!(sends(&css), 0, "B returns to choosing");
    }
    #[test] fn double_tap_sends_one() {
        // board: A, A two frames apart
        let v = run(false, &[(Some(31), true, false), (Some(31), false, false), (Some(31), true, false), (None, false, false)]);
        assert_eq!(sends(&v), 1);
        // CSS: both A's land before the picked fighter shows (the pick lands late): the second counts as the confirm
        let css = run(true, &[(None, true, false), (None, false, false), (None, true, false), (Some(20u8), false, false), (None, false, false)]);
        assert_eq!(sends(&css), 1);
        // a second A after DOUBLE_TAP_FRAMES is a fresh press, not a confirm
        let mut late = vec![(None, true, false)]; late.extend(std::iter::repeat((None, false, false)).take(DOUBLE_TAP_FRAMES as usize));
        late.push((None, true, false)); late.push((Some(20u8), false, false));
        assert_eq!(sends(&run(true, &late)), 0);
    }
    /// Board: A on a struck tile (no offer), a flick to an open tile, then A: that A asks, never sends.
    #[test] fn board_second_a_never_sends_unasked() {
        let v = run(false, &[(None, true, false), (Some(32), false, false), (Some(32), true, false), (Some(32), false, false)]);
        assert_eq!(v, [ConfirmAct::Ask(32)]); assert_eq!(sends(&v), 0);
    }
    #[test] fn moving_off_the_offer_cancels() {
        let v = run(false, &[(Some(31), true, false), (Some(32), false, false), (Some(32), true, false)]);
        assert_eq!(v, [ConfirmAct::Ask(31), ConfirmAct::Cancel, ConfirmAct::Ask(32)]);
    }
}
