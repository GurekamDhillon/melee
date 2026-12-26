//! The main menu's rows (port): the five retail rows, plus NUCLEUS last while its switch is on.

/// The NUCLEUS row's selection id: the one after retail's five, so ids and screen positions stay the same numbers.
pub const NUCLEUS_SEL: i32 = 5;

/// How many rows the main menu shows.
pub fn rows(nucleus: bool) -> i32 {
    if nucleus { NUCLEUS_SEL + 1 } else { NUCLEUS_SEL }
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
    fn nucleus_is_the_last_of_six() {
        assert_eq!(rows(false), 5);
        assert_eq!(rows(true), 6);
        assert_eq!(NUCLEUS_SEL, rows(true) - 1);
    }
}
