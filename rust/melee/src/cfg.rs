//! The port's settings.cfg through `melee_data::settings` (the port of gw_settings.c): the
//! environment (`MELEE_<KEY>`) wins, then `settings.cfg` beside the executable (or
//! `MELEE_SETTINGS_CFG`), then our own start files (`MELEE_DEFAULT_<KEY>`), then the default. Mostly launcher
//! preferences; the settings overlay's offline rules (play.rs `offline_rules_allowed`) are the only values here that
//! reach the game, on plain offline runs.

use melee_data::settings::Settings;
use melee_engine::arena::{SysScope, SysStatic};
use std::sync::mpsc;

/// The file, with every change handed to [`later`] in it.
pub fn open() -> Settings {
    flush();
    Settings::open_default()
}

type Change = Box<dyn FnOnce(&mut Settings) + Send>;
/// The worker's queue; none until something is saved. Off the rollback image, and no count of what is left beside it: a load
/// puts a plain static back to an earlier frame while the worker goes on.
static WORKER: SysStatic<Option<mpsc::Sender<Change>>> = SysStatic::new(|| None);

fn apply(change: Change) {
    if !crate::data_home::may_save_settings() {
        return eprintln!("settings: not saved in this run (MELEE_SETTINGS_CFG gives it a file of its own)");
    }
    let mut s = Settings::open_default();
    change(&mut s);
    if !s.last_save_ok() {
        eprintln!("settings: {} could not be written", s.path().display());
    }
}

/// Change the file off the game thread, where a write can take milliseconds: one worker, in the order given. `change` never
/// calls [`open`], which waits for it.
pub fn later(change: impl FnOnce(&mut Settings) + Send + 'static) {
    WORKER.with(|w| {
        let worker = w.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let _ = std::thread::Builder::new().name("settings".into()).spawn(move || rx.into_iter().for_each(apply));
            tx
        });
        if let Err(no_worker) = worker.send(Box::new(change)) {
            apply(no_worker.0);
        }
    });
}

/// [`later`], for one value.
pub fn save(key: &str, value: &str) {
    let _s = SysScope::enter();
    let (key, value) = (key.to_string(), value.to_string());
    later(move |s| s.set_str(&key, &value));
}

/// Wait for [`later`]: before the process ends or starts another one.
pub fn flush() {
    let _s = SysScope::enter();
    let (done, wait) = mpsc::channel();
    WORKER.with(|w| w.as_ref().map(|w| w.send(Box::new(move |_| _ = done.send(())))));
    let _ = wait.recv(); // no worker: `done` is gone, and this is over at once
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

    #[test]
    fn saves_keep_their_order_and_the_next_reader_waits() {
        let p = std::env::temp_dir().join(format!("cfg_later_{}.cfg", std::process::id()));
        for n in 0..20 {
            let p = p.clone();
            super::later(move |s| {
                std::thread::sleep(std::time::Duration::from_millis(2));
                s.set_path(p);
                s.set_int("music", n);
                s.set_int(&format!("n{n}"), n);
            });
        }
        let _ = super::open();
        let mut s = Settings::new(&p);
        assert_eq!((s.get_int("music", -1), s.get_int("n0", -1), s.len()), (19, 0, 21));
        let _ = std::fs::remove_file(&p);
    }
}
