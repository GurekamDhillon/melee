//! The game's sign-in to the ladder site: moved to the `melee_ladder` crate (`melee_ladder::auth`, shared with the
//! melee.rs plugin); re-exported here at its old path. What stays is where the game's settings come from.
pub use melee_ladder::auth::*;

/// The configured native app (`Oidc::configured_with`), the environment first, then settings.cfg (`ladder_issuer`,
/// `ladder_client_id`, `ladder_project_id`), then the built-in values.
pub fn configured() -> Result<Oidc, String> {
    Oidc::configured_with(&settings_value)
}

/// One settings.cfg value as stored (read anew each time, as before the move).
fn settings_value(key: &str) -> Option<String> {
    let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
    let (found, v) = s.get_str(key, 512, None);
    found.then(|| String::from_utf8_lossy(&v).into_owned())
}
