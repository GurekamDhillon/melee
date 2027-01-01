//! Engine host (consolidation plan step 5): the OS heaps, the DVD seam and the archive images the game's own
//! loaders (`lbFile`, `lbArchive`, `HSD_ArchiveParse`) run on. No game logic lives here.
#![allow(static_mut_refs, non_snake_case, clippy::missing_safety_doc)]
// every `eprintln!` in this crate goes through `logq` (a worker thread never touches stdio; see there)
macro_rules! eprintln {
    () => { $crate::logq::line(::std::string::String::new()) };
    ($($t:tt)*) => { $crate::logq::line(::std::format!($($t)*)) };
}
pub mod logq;
pub mod nantrap;
pub mod arena;
pub mod heap24;
pub mod asset;
pub mod recheap;
pub mod geno_host;
pub mod fighter_controls;
pub mod geno_wasm;
pub mod skins_host;
pub mod own_fx;
pub mod props;
pub mod part_looks;
pub mod figure;
pub mod skin_checks;
pub mod script_host;
pub mod snap_host;
pub mod uigen;
pub mod mex_host;
pub mod fighter_art;
pub mod stage_art;
pub mod mexid;
pub mod mex_guest;
#[cfg(feature = "referee")]
pub mod live_referee;
#[cfg(feature = "referee")]
mod referee_item_vars;
#[cfg(feature = "referee")]
mod referee_gr_views;
#[cfg(feature = "referee")]
mod referee_mv_views;
pub mod mex_bridge;
pub mod archive;
pub mod card;
#[cfg(feature = "corev1")]
pub mod card_host;
pub mod cdata;
pub mod cow;
pub mod pagewatch;
pub mod hwwatch;
pub mod crash;
pub mod dat_custom;
pub mod dat_regress;
pub mod dat_types;
pub mod extattr;
pub mod dvd;
pub mod yakumono_layouts;
pub mod engine;
pub mod ext_dispatch;
pub mod gcm;
pub mod gxbridge;
pub mod gxbridge_gen;
pub mod host;
pub mod swaps;
pub mod install;
pub mod lowmem;
pub mod os;
pub mod scenario;
pub mod present_mask;
pub mod seams;
pub mod seams_gen;
pub mod view;
pub mod snapshot;
pub mod snapmask;
pub mod workers;

pub use engine::Engine;
pub use host::Host;
pub use install::install;
