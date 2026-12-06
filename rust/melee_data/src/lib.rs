//! Saves, settings, mods and replays: the data-file half of pc/platform.
//!
//! * [`settings`]: `settings.cfg` (pc/platform/gw_settings.c).
//!
//! Everything here is checked against the C build's own code or files; see tests/.

pub mod card;
pub mod crashlog;
pub mod cfmt;
pub mod gdlp;
pub mod modreg;
pub mod netid;
pub mod player;
pub mod replay;
pub mod slippi_pad;
pub mod slp;
pub mod slp_conform;
pub mod sysfiles;
pub mod vcdiff;
pub mod settings;
