//! The port's settings.cfg through `melee_data::settings` (the port of gw_settings.c): the
//! environment (`MELEE_<KEY>`) wins, then `settings.cfg` beside the executable (or
//! `MELEE_SETTINGS_CFG`), then our own start files (`MELEE_DEFAULT_<KEY>`), then the default. Mostly launcher
//! preferences; the settings overlay's offline rules (play.rs `offline_rules_allowed`) are the only values here that
//! reach the game, on plain offline runs.

use melee_data::settings::Settings;

pub fn open() -> Settings {
    Settings::open_default()
}

/// A 0/1-style preference: `MELEE_<KEY>` / `key=` in settings.cfg, else `dflt`.
pub fn flag(key: &str, dflt: bool) -> bool {
    open().get_int(key, dflt as i32) != 0
}

/// A string preference, `None` when neither the environment nor the file has a nonempty value.
pub fn text(key: &str) -> Option<String> {
    let v = open().str_or(key, "");
    (!v.is_empty()).then_some(v)
}

#[cfg(test)]
mod tests {
    use melee_data::settings::Settings;

    #[test]
    fn file_then_default_env_wins() {
        let p = std::env::temp_dir().join(format!("cfg_{}.cfg", std::process::id()));
        std::fs::write(&p, "audio=0\nmods_dir=D:/m\n").unwrap();
        let env = [("MELEE_SKIP_INTRO", "1"), ("MELEE_DEFAULT_AUDIO", "1"), ("MELEE_DEFAULT_MODS_DIR", "D:/start"), ("MELEE_DEFAULT_MUSIC", "80"), ("MELEE_DEFAULT_FULLSCREEN", "borderless")];
        let mut s = Settings::with_env(&p, Box::new(move |k| env.iter().find(|e| e.0 == k).map(|e| e.1.into())));
        assert_eq!(s.get_int("audio", 1), 0);
        assert_eq!(s.get_int("skip_intro", 0), 1);
        assert_eq!(s.get_int("mods", 1), 1);
        assert_eq!(s.str_or("mods_dir", ""), "D:/m");
        // what our own start files say counts where nothing is saved
        assert_eq!(s.get_int("music", 100), 80);
        assert_eq!(s.str_or("fullscreen", "off"), "borderless");
        let _ = std::fs::remove_file(&p);
    }
}
