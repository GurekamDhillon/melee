//! The game's sign-in to the ladder site: moved to the `melee_ladder` crate (`melee_ladder::auth`, shared with the
//! melee.rs plugin); re-exported here at its old path. What stays is where the game's settings come from.
pub use melee_ladder::auth::*;

/// The configured native app (`Oidc::configured_with`), the environment first, then settings.cfg (`ladder_issuer`,
/// `ladder_client_id`, `ladder_project_id`), then the built-in values.
pub fn configured() -> Result<Oidc, String> {
    match melee_ladder::api::selected_server() {
        Some(server) => Oidc::discover(server),
        None => Oidc::configured_with(&settings_value),
    }
}

/// One settings.cfg value as stored (read anew each time, as before the move).
fn settings_value(key: &str) -> Option<String> {
    let mut s = melee_data::settings::Settings::new(melee_data::settings::default_path());
    let (found, v) = s.get_str(key, 512, None);
    found.then(|| String::from_utf8_lossy(&v).into_owned())
}

/// Set the default ladder server for subsequent launches.
pub fn server_command(args: &[String]) -> Result<(), String> {
    let [address] = args else { return Err("usage: melee ladder-server <https://host[:port]|default>".into()) };
    save_server(if address == "default" { "" } else { address })
}

pub fn saved_server() -> String {
    settings_value("ladder_server").unwrap_or_default()
}

fn parse_server(address: &str) -> Result<Option<melee_ladder::api::Base>, String> {
    let address = address.trim();
    if address.is_empty() {
        return Ok(None);
    }
    let server = melee_ladder::api::server_address(address)?;
    Ok((server != melee_ladder::api::Base::real()).then_some(server))
}

pub fn save_server(address: &str) -> Result<(), String> {
    let server = parse_server(address)?;
    if parse_server(&saved_server()).ok().as_ref() != Some(&server) {
        clear_server_sign_in(server.as_ref())?;
    }
    let mut settings = melee_data::settings::Settings::new(melee_data::settings::default_path());
    settings.set_str("ladder_server", address.trim());
    settings.last_save_ok().then_some(()).ok_or("could not save the ladder server".into())
}

pub fn select_saved_server() -> Result<(), String> {
    if let Some(server) = parse_server(&saved_server())? {
        melee_ladder::api::select_server(server);
    }
    Ok(())
}
