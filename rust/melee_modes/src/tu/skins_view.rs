//! What the menus and the HUD read about skin costumes (presentation only; the sim never reads any of it). The
//! engine's skins_host registry answers through these hooks (`melee_engine::skins_host::install`); unset (unit tests,
//! a run without skins) every costume is retail.
//!
//! The retail art atlases (the CSS portraits, the stock icons) hold only each fighter's own colour rows: the CSP atlas
//! is `ft_hudindex + row * 0x1E`, the stock atlas `base + row * 30`. A skin costume's index is past those rows (it is
//! appended after the fighter's own colours), so `index * 0x1E` would land on ANOTHER fighter's cell (Falco's fifth
//! costume showed Zelda's portrait). [`art_row`] is the only row the atlases may be indexed with.
#![allow(non_upper_case_globals, static_mut_refs)]

/// skins_host `RetailColorCK`: the retail colour a skin costume stands in for (its `like`), else the colour itself.
pub static mut RETAIL_COLOR: Option<fn(i32, i32) -> i32> = None;
/// skins_host `ArtOpenCK`: a .gxtex handle for a skin costume's own art (1 portrait, 2 stock icon), -1 for none.
pub static mut ART_OPEN: Option<fn(i32, i32, i32) -> i32> = None;
/// skins_host `NameCK`: a skin costume's own name (None: a retail colour).
pub static mut NAME: Option<fn(i32, i32) -> Option<&'static str>> = None;
/// skins_host `OwnSourceCK(..).is_some()`: the skin's skeleton passed, so its wearer may show it online (sent to the
/// other player only when it came from Nucleus).
pub static mut ONLINE_SAFE: Option<fn(i32, i32) -> bool> = None;
/// melee cosmetics_convert.rs, by external character: (retail colour, the costume that takes its place).
pub static mut PICKS: Option<fn(i32) -> Vec<(u8, u8)>> = None;
/// melee stage_looks.rs, by port and external character: the same of the wardrobe's mixes. Every one is in it.
pub static mut MIXES: Option<fn(usize, i32) -> Vec<(u8, u8)>> = None;
/// The colour of a mix that isn't this port's: it takes no place, and no list has it.
pub const NOWHERE: u8 = 0xFF;
/// The player took a picked costume off.
pub static mut DROP_PICK: Option<fn(i32, u8)> = None;
/// The old skins that could not become slots: (name, reason).
pub static mut BROKEN: Option<fn(i32) -> Vec<(String, String)>> = None;
/// melee nucleus_page_host.rs: every installed skin. skins_host: the fighter (`nucleus_page::FIGHTERS`) of an external
/// character.
pub static mut ROWS: Option<fn() -> Vec<super::looks::Have>> = None;
pub static mut FIGHTER: Option<fn(i32) -> i32> = None;
/// skins_host `generation()`: monotonically incremented whenever skin rows change.
pub static mut GENERATION: Option<fn() -> u64> = None;

pub fn generation() -> u64 {
    unsafe { GENERATION }.map_or(0, |f| f())
}

/// (retail colour, the costume that takes its place on a port's door), and what is [`NOWHERE`].
pub fn picks(port: usize, ck: i32) -> Vec<(u8, u8)> {
    let mut picks = unsafe { MIXES }.map_or(Vec::new(), |f| f(port, ck));
    let taken = picks.iter().any(|p| p.0 == 0);
    picks.extend(old_picks(ck).into_iter().filter(|p| p.0 != 0 || !taken));
    picks
}

fn old_picks(ck: i32) -> Vec<(u8, u8)> {
    unsafe { PICKS }.map_or(Vec::new(), |f| f(ck))
}

/// The player took `costume` off, which may have been a picked one.
pub fn drop_pick(ck: i32, costume: u8) {
    if let Some(drop) = unsafe { DROP_PICK }.filter(|_| old_picks(ck).iter().any(|p| p.1 == costume)) {
        drop(ck, costume);
    }
}

/// The fighter's own (retail) costume count, from the game's table (`lbl_803D51A0[ckind][0]`); None past the cast.
pub fn retail_count(ck: i32) -> Option<i32> {
    let t = &super::gm_1601::LBL_803D51A0;
    (0..t.len() as i32).contains(&ck).then(|| t[ck as usize][0] as i32)
}

/// The retail colour costume `color` of `ck` stands in for (a skin's `like`), else `color`.
pub fn retail_color(ck: i32, color: i32) -> i32 {
    match unsafe { RETAIL_COLOR } {
        Some(f) => f(ck, color),
        None => color,
    }
}

/// The row of `ck`'s retail art atlases that costume `color` may be drawn from: the colour itself when it is one of
/// the fighter's own, else the skin's `like` colour, else the default (row 0). Never a row past the fighter's own, so
/// never another fighter's cell. A CharacterKind past the retail cast keeps the six-row rule it had.
pub fn art_row_with(ck: i32, color: i32, like: &dyn Fn(i32, i32) -> i32) -> i32 {
    let n = retail_count(ck).unwrap_or(6).max(1);
    if (0..n).contains(&color) {
        return color;
    }
    let l = like(ck, color);
    if (0..n).contains(&l) { l } else { 0 }
}
pub fn art_row(ck: i32, color: i32) -> i32 {
    art_row_with(ck, color, &retail_color)
}

/// Whether costume `color` of `ck` is one of the skin rows appended after the fighter's own colours.
pub fn is_skin(ck: i32, color: i32) -> bool {
    // the registry row (its raw name), not the plate's filtered name: a title the font cannot draw still has its art
    retail_count(ck).is_some_and(|n| color >= n) && unsafe { NAME }.and_then(|f| f(ck, color)).is_some()
}

/// A skin costume's .gxtex handle for `what` (1 portrait, 2 stock icon), -1 for none.
pub fn art_open(ck: i32, what: i32, color: i32) -> i32 {
    match unsafe { ART_OPEN } {
        Some(f) => f(ck, what, color),
        None => -1,
    }
}

/// A skin costume's name as the door plate shows it: printable ASCII the game font draws (letters, digits, space and
/// `. , - ' :`), at most 23 characters, trimmed. None for a retail colour or a name with nothing drawable left.
pub fn name(ck: i32, color: i32) -> Option<String> {
    let raw = unsafe { NAME }.and_then(|f| f(ck, color))?;
    plate_name(raw)
}
pub fn plate_name(raw: &str) -> Option<String> {
    let s: String = raw.trim_start().chars().filter(|c| c.is_ascii_alphanumeric() || " .,-':".contains(*c)).take(23).collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Whether the skin `color` of `ck` is online safe (its marking on the door plate).
pub fn online_safe(ck: i32, color: i32) -> bool {
    unsafe { ONLINE_SAFE }.is_some_and(|f| f(ck, color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retail_colours_are_their_own_row() {
        let like = |_: i32, _: i32| -> i32 { panic!("a retail colour never asks for its like") };
        for ck in 0..26 {
            for c in 0..retail_count(ck).unwrap() {
                assert_eq!(art_row_with(ck, c, &like), c);
            }
        }
    }

    #[test]
    fn skin_rows_use_their_like_and_never_pass_the_fighter() {
        // Falco (CKind 20) has four colours: a skin at 4 or 5 with like 2 draws row 2; a bad like draws row 0
        assert_eq!(retail_count(20), Some(4));
        assert_eq!(art_row_with(20, 4, &|_, _| 2), 2);
        assert_eq!(art_row_with(20, 5, &|_, _| 5), 0);
        assert_eq!(art_row_with(20, 5, &|_, _| -1), 0);
        assert_eq!(art_row_with(20, 200, &|_, c| c), 0);
    }

    #[test]
    fn plate_names() {
        assert_eq!(plate_name("Monochrome Falco").as_deref(), Some("Monochrome Falco"));
        assert_eq!(plate_name("  DBZ: Goku (Red) %s  ").as_deref(), Some("DBZ: Goku Red s"));
        assert_eq!(plate_name("A very long skin name that goes on").as_deref(), Some("A very long skin name t"));
        assert_eq!(plate_name("%%"), None);
        assert_eq!(plate_name("ÉÉ"), None);
    }
}
