//! The main menu's rows (port): the five retail rows plus the extra rows this build adds. mnmain.rs reads the order,
//! the wrap and the screen slots from here.

/// The Envoy row's selection id. Extra rows have fixed ids, whichever of them are present.
pub const ENVOY_SEL: i32 = 5;
/// The NUCLEUS row's selection id.
pub const NUCLEUS_SEL: i32 = 6;

/// The rows on screen: `order[..n]` = the selection ids, top to bottom (the rest is -1).
#[derive(Clone, Copy)]
pub struct Rows {
    pub order: [i32; 7],
    pub n: usize,
}

/// The main menu's rows: Envoy under Vs. Mode, NUCLEUS last.
pub fn rows(envoy: bool, nucleus: bool) -> Rows {
    let mut r = Rows { order: [-1; 7], n: 0 };
    for (sel, on) in [(0, true), (1, true), (ENVOY_SEL, envoy), (2, true), (3, true), (4, true), (NUCLEUS_SEL, nucleus)] {
        if on {
            r.order[r.n] = sel;
            r.n += 1;
        }
    }
    r
}

impl Rows {
    /// The row's screen position from the top; None when the row is absent.
    pub fn slot(&self, sel: i32) -> Option<usize> {
        self.order[..self.n].iter().position(|&s| s == sel)
    }
    /// The selection `dir` rows below `sel` (negative: above), wrapping; an absent `sel` gives the first row.
    pub fn step(&self, sel: i32, dir: i32) -> i32 {
        match self.slot(sel) {
            Some(at) => self.order[(at as i32 + dir).rem_euclid(self.n as i32) as usize],
            None => self.order[0],
        }
    }
}

/// `MELEE_NUCLEUS_PAGE=1`: the main menu has the NUCLEUS row (off by default; read once).
pub fn nucleus_enabled() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_NUCLEUS_PAGE").is_ok_and(|v| v == "1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders() {
        let o = |e, n| { let r = rows(e, n); r.order[..r.n].to_vec() };
        assert_eq!(o(false, false), [0, 1, 2, 3, 4]);
        assert_eq!(o(true, false), [0, 1, 5, 2, 3, 4]);      // today's Envoy menu, unchanged
        assert_eq!(o(false, true), [0, 1, 2, 3, 4, 6]);
        assert_eq!(o(true, true), [0, 1, 5, 2, 3, 4, 6]);
    }
    #[test]
    fn slots_and_steps() {
        let r = rows(true, true);
        assert_eq!((r.slot(5), r.slot(2), r.slot(6)), (Some(2), Some(3), Some(6)));
        assert_eq!(rows(false, true).slot(6), Some(5));
        assert_eq!(rows(false, true).slot(5), None);
        assert_eq!((r.step(6, 1), r.step(0, -1), r.step(1, 1)), (0, 6, 5));
        assert_eq!(rows(false, false).step(6, 1), 0);
    }
}
