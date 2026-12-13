//! The melee.rs ladder client without the engine (docs/rust-port/notes/ladder-client.md): what the game's ladder
//! thread and the melee.rs plugin for Melee Unlocked share. No engine, scene, GX or game type is used here; the game
//! (`melee`) keeps the scene hooks, the select's cells, the set flow and the replay capture, and re-exports these
//! modules at their old paths (`ladder_api`, `ladder_auth`, `ladder_proc`, and parts of `ladder_client`).
//!
//! * [`api`]: the site's HTTP API (`melee.rs`, a staging host, or the tests' loopback mock): a signed-in call, the
//!   replay upload, the melee:// screens' GET.
//! * [`auth`]: the sign-in (OAuth 2.0 code + PKCE with a loopback redirect, against the site's Zitadel), the token
//!   refresh, the account and install-key files (`%APPDATA%\melee-rs\`, `$XDG_CONFIG_HOME/melee-rs/` or
//!   `~/.config/melee-rs/`, `~/Library/Application Support/melee-rs/`), the upload's signed message.
//! * [`queue`]: the queue / pairing states and their parser.
//! * [`upload`]: a finished game's upload job, its on-disk spool, the retry schedule, the signed request's headers.
//! * [`procedure`]: a bracket set's procedure state (strikes, bans, picks) and its pure helpers.
//! * [`stage`]: a ladder set's stage rule (`random_then_loser_picks`): its fields, the pick, the refusals.
//! * [`live`]: a ladder game's live push, its engine-free half: who pushes, the ingest messages, the push URL.
//! * [`client`]: a small blocking client over all of it, for a worker thread.
//! * [`json`], [`inlimits`], [`https`], [`home`]: the engine-free helpers they use (copies of the game's
//!   `melee_net::slippi_mm::Json`, `melee_core::inlimits`, `melee_net::https` and `data_home`'s folder; the game's
//!   tests check that each copy still agrees with its original).
//!
//! Feature `real-net`: TLS (rustls + ring + webpki roots). Without it no https:// request is made (the error says
//! so); the plain-http loopback base works either way. The game's `real-net` feature turns it on.
pub mod api;
pub mod auth;
pub mod client;
pub mod home;
pub mod https;
pub mod inlimits;
pub mod json;
pub mod live;
pub mod procedure;
pub mod queue;
pub mod skin_report;
pub mod stage;
pub mod upload;

#[cfg(test)]
mod http_mock;
