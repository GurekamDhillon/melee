//! Host-written state that the game crates read, kept out of the rollback image.
//!
//! A rollback load copies every byte of the game crates' writable statics back (`melee_engine::snapmask`: every
//! `melee*` / `brawl*` crate except the host crates). It does that with plain stores, while host threads keep running.
//! A value a host thread reads or writes at any time (the online select's session number, its shared cells) does not
//! belong there. The load would rewind it, and its copy would race the host's atomic accesses. This crate is in
//! snapmask's `HOST_CRATES`, so its statics are never in a snapshot and a load never touches them (round 3 review,
//! Nov 29).
//!
//! The values are plain atomics. The typed cells behind the pointers are made and read by `melee_modes`
//! (`slippi_css::HostCell`), on the system heap.

#![no_std]

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64};

/// The online select's session number (`slippi_css::session`).
pub static SELECT_SESSION: AtomicU64 = AtomicU64::new(0);
/// Rollback games alive in this process (`slippi_css::RollbackLive`).
pub static ROLLBACK_LIVE: AtomicU32 = AtomicU32::new(0);
/// Matches set up so far (`melee_engine::swaps::match_no`): a rollback in one must not count it again.
pub static MATCHES: AtomicU32 = AtomicU32::new(0);
/// `slippi_css::ONLINE`'s cell (a `Mutex<Online>` on the system heap), set once.
pub static SELECT_ONLINE: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `slippi_css::USER`'s cell.
pub static SELECT_USER: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `slippi_online::CODE_DONE`'s cell.
pub static DIRECT_CODE: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

/// Render interpolation's pose capture is on (`melee_runtime::pose_capture::ON`; set by the presenter's interpolation
/// switch). Host state: in a game crate a rollback load put back the value of the snapshot's time, so a load could
/// turn capture off while the presenter, the GX decode setup and the pose builder ran on with it on (rv29 H1).
pub static POSE_CAPTURE: AtomicBool = AtomicBool::new(false);
/// `slippi_css::LADDER`'s cell (the ladder's panel on the online select, written by melee/src/ladder_ranked.rs).
pub static SELECT_LADDER: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `slippi_online::GATE`'s cell (the ladder gate on the online menu, written by melee/src/ladder_ranked.rs).
pub static LADDER_GATE: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `slippi_css::PROC`'s cell (a bracket set's procedure on the online select and its stage select, written by
/// melee/src/ladder_ranked.rs from the ladder thread's view).
pub static SELECT_PROC: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `setflow_opt::OPT`'s cell (the optimistic move the set-flow screens show pending until the site answers).
pub static SELECT_OPT: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `slippi_proc::BOARD_CONFIRM`'s cell (the strike board's "LOCK IN?" question: the stage asked, and the double tap).
pub static SELECT_BOARD: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `slippi_css::CSS_CONFIRM`'s cell (the set flows' "LOCK IN?" on the character select: the fighter asked, the double
/// tap, and the door start).
pub static SELECT_CSS_CONFIRM: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `select_scene::HOOKS`'s cell (the in-scene set-flow screens: the sprites the select scenes draw, written by the
/// set-flow layer's tick in melee/src/setflow/scene, read by the select scenes' own render object).
pub static SELECT_SCENE: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// `slippi_chat::SHARED`'s cell: the online select's quick chat (message tables, names, the sends and the bubbles to show).
pub static SELECT_CHAT: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
