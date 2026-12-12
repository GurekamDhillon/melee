//! The per-user data folder the ladder's files live in (a copy of `melee`'s `data_home::config_base` / `dir`, which
//! the rest of the game uses; `melee`'s tests check that both name the same folder): `%APPDATA%\melee-rs` on Windows,
//! `$XDG_CONFIG_HOME/melee-rs` or `~/.config/melee-rs` on Linux, `~/Library/Application Support/melee-rs` on macOS.
use std::path::PathBuf;

/// The per-user config dir: `%APPDATA%` (Windows), `$XDG_CONFIG_HOME` or `~/.config` (Linux), `~/Library/Application
/// Support` (macOS).
pub fn config_base() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    #[cfg(windows)]
    let base = var("APPDATA");
    #[cfg(target_os = "macos")]
    let base = var("HOME").map(|h| h.join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")));
    base
}

/// The per-user config dir's `melee-rs` folder (no folder is made here).
pub fn dir() -> Option<PathBuf> {
    config_base().map(|d| d.join("melee-rs"))
}
