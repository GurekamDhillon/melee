//! In-match tag swap and the sim transition record (rust/mods/tag_fighter, host imports `gd_tag_*` /
//! `gd_transition_*` in melee_modhost).
//!
//! A tag pair rides the retail Zelda / Sheik transform path, which already swaps a fighter in place and is plain
//! game state (so it rolls back and resimulates like any other frame):
//! * spawn: `Player_80031AD0` (pl/player.c) creates the partner as the player's sub-fighter with
//!   `has_transformation` set, so `Fighter_Create` puts it to sleep (`ftCo_800BFD04`) beside the main one. The
//!   partner kind comes from `ftMapping_list[ckind].extra_internal_id`, set by `Player_MexSetPartner` from
//!   `MELEE_TAG_PARTNER` (melee_fighter `tu::player::tag_apply_partner`).
//! * swap: `ftCommon_8007EFC8` (ft/ftcommon.c, what `ftZd_SpecialLw` / `ftSk_SpecialLw` call) swaps
//!   `Player.transformed`, wakes the partner (`Fighter_UnkInitReset_80067C98`), copies position, facing, velocity,
//!   percent, items and camera, sleeps the outgoing fighter and runs the entry callback on the incoming one (here
//!   `ft_8008A2BC`, Wait). Afterwards the incoming fighter's OWN percent is restored (each character keeps its
//!   percent); stocks are the player's, so the team shares them.
//!
//! The transition (shared shape with the stage switch, port/stagesw; envoy-plan.md section 3): REQUESTED (the mod
//! calls `begin`) -> FREEZE (game procs masked for `len` frames, the retail pause mechanism: `gm_SetDbPauseFlag` with
//! the mask row `gm_803DA888[TRANSITION_PAUSE_BIT]`, the same mask as the Start pause) -> SWAP (applied between
//! logic frames, after the `frame.run_procs` post chain) -> RELEASE (mask cleared; the next frame runs). Everything
//! here is a static, so the snapshot covers it; the cinematic is drawn by a presentation mod from this record and
//! never writes back.
#![allow(non_snake_case, non_upper_case_globals, static_mut_refs, clippy::missing_safety_doc)]

use melee_fighter::tu::player as pl;
use melee_types::*;

pub const TAG_NOT_GAMEPLAY: i32 = -1;
pub const TAG_NO_PARTNER: i32 = -2;
pub const TAG_NOT_ACTIONABLE: i32 = -3;
pub const TAG_BUSY: i32 = -9;

/// The pause-mask row the transition freeze uses (`gm_803DA888[7]`, unused by retail; TARGET_PC sets it to the
/// Start pause's row so a player's own pause never clears the freeze).
pub const TRANSITION_PAUSE_BIT: i32 = 7;

pub const PHASE_IDLE: u8 = 0;
pub const PHASE_FREEZE: u8 = 1;
pub const KIND_TAG: u8 = 1;
/// Reserved for the stage switch (rust/mods/stage_switch) when it adopts the freeze.
pub const KIND_STAGE: u8 = 2;
/// A plain hold (the Envoy reward pick): no change at the release, released by the mod (`hold_release`).
pub const KIND_HOLD: u8 = 3;

/// The transition record (sim state; read-only for presentation).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Transition {
    pub phase: u8,
    pub kind: u8,
    pub slot: i8,
    pub skipped: u8,
    /// Frames spent frozen so far, and the planned length.
    pub frame: u16,
    pub len: u16,
    /// Fighter kinds of the outgoing and incoming fighter.
    pub from_kind: i16,
    pub to_kind: i16,
    /// `gm_match_frame`-like logic frame count at the last release (presentation: the entry reveal).
    pub released_at: u32,
    /// Releases so far this boot (presentation edge detect).
    pub count: u32,
}

pub static mut TRANSITION: Transition =
    Transition { phase: 0, kind: 0, slot: -1, skipped: 0, frame: 0, len: 0, from_kind: -1, to_kind: -1, released_at: 0, count: 0 };
/// Logic frames since boot (counted in `tick`), the clock the record's `released_at` uses.
pub static mut LOGIC_FRAMES: u32 = 0;
/// A swap queued by the mod (`gd_tag_swap`), applied after the frame's post chain.
pub static mut PENDING_SWAP: i8 = -1;
/// A stage transition's destination (ground kind) and the freeze frame its switch is applied at (KIND_STAGE).
pub static mut STAGE_TO: i32 = -1;
pub static mut STAGE_AT: u16 = 0;
/// A queued release of a KIND_HOLD freeze.
pub static mut PENDING_RELEASE: u8 = 0;
/// Envoy Quick Tag: the queued swap is a quick one (no freeze), and the hitlag-style pause (frames) the newcomer
/// gets after it.
pub static mut PENDING_QUICK: u8 = 0;
pub static mut QUICK_PAUSE: u8 = 0;

/// The live stage transition (Envoy "Fights 2", envoy-items-design.md section 10): no freeze; the fight runs on while
/// the presentation's rift sweeps across the screen, and the stage hands over on one frame (`at`) under the rift's
/// bright core. Plain statics: the snapshot covers them, so a rollback across any frame of it resimulates exactly.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Live {
    /// 0 idle, 1 running.
    pub phase: u8,
    /// 0 the hand-off is still to come, 1 handed over, 2 refused (the old stage stays; the rift just closes).
    pub done: u8,
    pub from: i16,
    pub to: i16,
    pub frame: u16,
    pub len: u16,
    /// The hand-off frame (moved on, at most LIVE_WAIT frames, while a fighter is mid-grab or respawning).
    pub at: u16,
    pub waited: u16,
    /// Transitions finished so far this boot (presentation edge detect).
    pub count: u32,
}
pub static mut LIVE: Live = Live { phase: 0, done: 0, from: -1, to: -1, frame: 0, len: 0, at: 0, waited: 0, count: 0 };
/// The most frames a live hand-off waits for a fighter to be free (a grab, a respawn) before it is refused.
pub const LIVE_WAIT: u16 = 90;
/// The engine's asset hint for a stage the live transition is going to (never sim-visible: it only warms the file
/// cache; the load is the same with or without it). Set at install.
pub static mut STAGE_HINT: Option<fn(i32)> = None;

/// Envoy Quick Tag (envoy-tag-rethink.md direction 1): queue a swap with no freeze. `any`: the 20-frame window after
/// the player dealt damage (a tag-cancel on hit): any state but the refused ones. Refused always:
/// - dead, on the respawn platform, entering (motion 0-13): the fighter is not in play;
/// - hitstun and tumble launch (Damage*, DamageFly*, Screw; 75-91, 156-157): the player is being hit, the tag must
///   not escape a combo;
/// - knocked down and teching (183-199): the down / tech states own invulnerability and a getup the swap would cut;
/// - its own hitlag (x2219_b5): the swap would cut the hitlag freeze; the press stays buffered;
/// - grabbing (victim_gobj) or grabbed / thrown (x1A5C): both fighters are bound to each other's state;
/// - holding an item (item_gobj): the item's owner would be the sleeping fighter;
/// - on the ledge (Cliff*, 252-259): the swap's ground / air carry cannot place the newcomer on the ledge;
/// - another swap or a freeze (a stage shift, a hold) running.
/// Outside the window: today's list plus jump squat, landing and shield (the study's "free to act").
pub unsafe fn quick(slot: i32, any: bool, pause: i32) -> i32 {
    melee_core::frameprof::note(melee_core::frameprof::Kind::Envoy, || melee_core::frameprof::Text::new().s("quick tag asked, slot ").n(slot as i64));
    if TRANSITION.phase != PHASE_IDLE || PENDING_SWAP >= 0 || PENDING_RELEASE != 0 || assist_busy(slot) || live_handoff_due() {
        return TAG_BUSY;
    }
    if partner_kind(slot) < 0 {
        return TAG_NO_PARTNER;
    }
    let f = fighter(entity(slot, 0));
    if f.is_null() {
        return TAG_NOT_GAMEPLAY;
    }
    let f = &*f;
    let m = f.motion_id as i32;
    let refused = m <= 13 || (75..=91).contains(&m) || (156..=157).contains(&m) || (183..=199).contains(&m)
        || (252..=259).contains(&m) || f.x2219_b5() != 0 || !f.victim_gobj.is_null() || !f.x1A5C.is_null()
        || !f.item_gobj.is_null();
    if refused {
        return TAG_NOT_ACTIONABLE;
    }
    if !any {
        let calm = matches!(m as ftCommon_MotionState, ftCo_MS_KneeBend | ftCo_MS_Landing | ftCo_MS_GuardOn
            | ftCo_MS_Guard | ftCo_MS_GuardOff | ftCo_MS_GuardSetOff);
        if !calm && check_ex(slot, true) != 0 {
            return TAG_NOT_ACTIONABLE;
        }
    }
    PENDING_SWAP = slot as i8;
    PENDING_QUICK = 1;
    QUICK_PAUSE = pause.clamp(0, 30) as u8;
    0
}

unsafe fn entity(slot: i32, i: i32) -> *mut HSD_GObj {
    let p = &*pl::Player_GetPtrForSlot(slot);
    p.player_entity[p.transformed[i as usize] as usize]
}

unsafe fn fighter(g: *mut HSD_GObj) -> *mut Fighter {
    if g.is_null() { core::ptr::null_mut() } else { (*g).user_data as *mut Fighter }
}

/// The partner's fighter kind of `slot` (the sleeping sub-fighter), or -1 if the slot has no tag pair.
pub unsafe fn partner_kind(slot: i32) -> i32 {
    if !(0..4).contains(&slot) || pl::TAG_SLOT[slot as usize] == 0 || crate::tu::petey::partner_caged() {
        return -1;
    }
    if pl::tag_inplace() {
        // the in-place prototype: the benched character, which has no fighter object
        return pl::tag_internal_kind(pl::TAG_BENCH_CK[slot as usize] as i32);
    }
    let f = fighter(entity(slot, 1));
    if f.is_null() { -1 } else { (*f).kind as i32 }
}

/// Whether `slot` could tag now (0) or why not: grounded, actionable (Wait / walk / dash / run / turn / squat),
/// not grabbed or grabbing, no item held, no transition running.
pub unsafe fn check(slot: i32) -> i32 {
    check_ex(slot, false)
}

/// `check`, optionally also in the air (actionable airborne: jump, aerial jump, fall).
pub unsafe fn check_ex(slot: i32, air: bool) -> i32 {
    if TRANSITION.phase != PHASE_IDLE || PENDING_SWAP >= 0 {
        return TAG_BUSY;
    }
    if partner_kind(slot) < 0 {
        return TAG_NO_PARTNER;
    }
    let f = fighter(entity(slot, 0));
    if f.is_null() {
        return TAG_NOT_GAMEPLAY;
    }
    let f = &*f;
    let m = f.motion_id as i32;
    let ok = matches!(m as ftCommon_MotionState,
        ftCo_MS_Wait | ftCo_MS_WalkSlow | ftCo_MS_WalkMiddle | ftCo_MS_WalkFast | ftCo_MS_Turn | ftCo_MS_Dash
        | ftCo_MS_Run | ftCo_MS_RunBrake | ftCo_MS_Squat | ftCo_MS_SquatWait | ftCo_MS_SquatRv);
    let air_ok = air && f.ground_or_air != GA_Ground && matches!(m as ftCommon_MotionState,
        ftCo_MS_JumpF | ftCo_MS_JumpB | ftCo_MS_JumpAerialF | ftCo_MS_JumpAerialB | ftCo_MS_Fall | ftCo_MS_FallF
        | ftCo_MS_FallB | ftCo_MS_FallAerial | ftCo_MS_FallAerialF | ftCo_MS_FallAerialB);
    if air_ok && f.victim_gobj.is_null() && f.x1A5C.is_null() && f.item_gobj.is_null() {
        return 0;
    }
    if !ok || f.ground_or_air != GA_Ground || !f.victim_gobj.is_null() || !f.x1A5C.is_null() || !f.item_gobj.is_null() {
        return TAG_NOT_ACTIONABLE;
    }
    0
}

/// Start the freeze for a tag of `slot` lasting `len` frames. Returns `check`'s code; on 0 the next logic frame is
/// frozen.
pub unsafe fn begin(slot: i32, len: i32) -> i32 {
    begin_ex(slot, len, false)
}

/// `begin` with air tags allowed (`air`): the incoming fighter enters Fall instead of Wait.
pub unsafe fn begin_ex(slot: i32, len: i32, air: bool) -> i32 {
    let rc = check_ex(slot, air);
    if rc != 0 {
        return rc;
    }
    let from = fighter(entity(slot, 0));
    freeze_begin(KIND_TAG, slot, len, (*from).kind as i32, partner_kind(slot));
    0
}

/// The kind-neutral freeze (also meant for the stage switch, port/stagesw: kind 2, from / to = ground kinds, its
/// change applied at the release): freeze the procs from the next logic frame on and fill the record.
pub unsafe fn freeze_begin(kind: u8, slot: i32, len: i32, from: i32, to: i32) {
    melee_core::frameprof::note(melee_core::frameprof::Kind::Envoy, || melee_core::frameprof::Text::new().s("freeze kind ").n(kind as i64).s(" slot ").n(slot as i64).s(" len ").n(len as i64));
    TRANSITION.phase = PHASE_FREEZE;
    TRANSITION.kind = kind;
    TRANSITION.slot = slot as i8;
    TRANSITION.skipped = 0;
    TRANSITION.frame = 0;
    TRANSITION.len = len.clamp(1, 3600) as u16;
    TRANSITION.from_kind = from as i16;
    TRANSITION.to_kind = to as i16;
    crate::tu::gmscene::gm_SetDbPauseFlag(TRANSITION_PAUSE_BIT);
}

/// Queue the swap + release (`skip` != 0: the player skipped the cinematic). Applied by `apply_pending`.
pub unsafe fn request_swap(skip: bool) -> i32 {
    melee_core::frameprof::note(melee_core::frameprof::Kind::Envoy, || melee_core::frameprof::Text::new().s("tag swap"));
    if TRANSITION.phase != PHASE_FREEZE {
        return TAG_BUSY;
    }
    TRANSITION.skipped = skip as u8;
    PENDING_SWAP = TRANSITION.slot;
    0
}

/// Per logic frame, after the `frame.run_procs` post chain (outside `HSD_GObj_RunProcs`).
pub unsafe fn tick() {
    LOGIC_FRAMES = LOGIC_FRAMES.wrapping_add(1);
    assist_tick();
    live_tick();
    if PENDING_SWAP >= 0 && PENDING_QUICK != 0 {
        // Envoy Quick Tag: no freeze; the newcomer gets a hitlag-style pause of its own (the foe runs on)
        let slot = PENDING_SWAP as i32;
        PENDING_SWAP = -1;
        PENDING_QUICK = 0;
        swap(slot);
        let g = entity(slot, 0);
        let f = fighter(g);
        if QUICK_PAUSE > 0 && !f.is_null() {
            (*f).dmg.x195c_hitlag_frames = QUICK_PAUSE as f32;
            melee_fighter::tu::fighter::Fighter_UnkRecursiveFunc_8006D044(g);
        }
        TRANSITION.count = TRANSITION.count.wrapping_add(1);
    } else if PENDING_SWAP >= 0 {
        let slot = PENDING_SWAP as i32;
        PENDING_SWAP = -1;
        swap(slot);
        TRANSITION.phase = PHASE_IDLE;
        TRANSITION.released_at = LOGIC_FRAMES;
        TRANSITION.count = TRANSITION.count.wrapping_add(1);
        crate::tu::gmscene::gm_ClearDbPauseFlag(TRANSITION_PAUSE_BIT);
    } else if PENDING_RELEASE != 0 {
        PENDING_RELEASE = 0;
        release();
    } else if TRANSITION.phase == PHASE_FREEZE {
        TRANSITION.frame = TRANSITION.frame.saturating_add(1);
        if TRANSITION.kind == KIND_STAGE {
            if TRANSITION.frame == STAGE_AT && STAGE_TO >= 0 {
                let rc = crate::tu::stage_hop::switch_to(STAGE_TO);
                if rc != 0 {
                    eprintln!("transition: stage switch to {STAGE_TO} refused at apply ({rc})");
                }
                STAGE_TO = -1;
            }
            if TRANSITION.frame >= TRANSITION.len {
                release();
            }
        }
    }
}

unsafe fn release() {
    TRANSITION.phase = PHASE_IDLE;
    TRANSITION.released_at = LOGIC_FRAMES;
    TRANSITION.count = TRANSITION.count.wrapping_add(1);
    crate::tu::gmscene::gm_ClearDbPauseFlag(TRANSITION_PAUSE_BIT);
}

/// A stage switch under the transition freeze: frozen for `len` frames, the switch applied halfway (under the cover),
/// released at the end. Returns `stage_hop::check`'s code, or TAG_BUSY while another transition runs.
pub unsafe fn stage_begin(grkind: i32, len: i32) -> i32 {
    if TRANSITION.phase != PHASE_IDLE || PENDING_SWAP >= 0 || PENDING_RELEASE != 0 || LIVE.phase != 0 {
        return TAG_BUSY;
    }
    if crate::tu::petey::active() {
        return crate::tu::stage_hop::HOP_UNSUPPORTED; // the boss arena stays put
    }
    let rc = crate::tu::stage_hop::check(grkind);
    if rc != 0 {
        return rc;
    }
    let len = len.clamp(2, 600);
    STAGE_TO = grkind;
    STAGE_AT = (len / 2) as u16;
    freeze_begin(KIND_STAGE, -1, len, crate::tu::stage_hop::current(), grkind);
    0
}

/// A live stage transition to `grkind`: `len` frames (60-600) with the fight running, the hand-off at frame `at`
/// (clamped inside). Returns `stage_hop::check`'s code, or TAG_BUSY while any transition runs.
pub unsafe fn stage_live_begin(grkind: i32, len: i32, at: i32) -> i32 {
    if LIVE.phase != 0 || TRANSITION.phase != PHASE_IDLE || PENDING_SWAP >= 0 || PENDING_RELEASE != 0 {
        return TAG_BUSY;
    }
    if crate::tu::petey::active() {
        return crate::tu::stage_hop::HOP_UNSUPPORTED;
    }
    let rc = crate::tu::stage_hop::check(grkind);
    if rc != 0 {
        return rc;
    }
    let len = len.clamp(60, 600);
    LIVE = Live {
        phase: 1,
        done: 0,
        from: crate::tu::stage_hop::current() as i16,
        to: grkind as i16,
        frame: 0,
        len: len as u16,
        at: at.clamp(10, len - 20) as u16,
        waited: 0,
        count: LIVE.count,
    };
    if let Some(h) = STAGE_HINT {
        h(grkind);
    }
    melee_core::frameprof::note(melee_core::frameprof::Kind::Envoy, || melee_core::frameprof::Text::new().s("live stage transition to ").n(grkind as i64));
    0
}

/// The hand-off is this frame or waiting: a quick tag must not land on the same frame as the carry.
unsafe fn live_handoff_due() -> bool {
    LIVE.phase == 1 && LIVE.done == 0 && LIVE.frame + 1 >= LIVE.at
}

/// Per logic frame (first in `tick`): advance the live transition; the hand-off runs the switch with the live carry.
unsafe fn live_tick() {
    if LIVE.phase == 0 {
        return;
    }
    LIVE.frame = LIVE.frame.saturating_add(1);
    if LIVE.done == 0 && LIVE.frame >= LIVE.at {
        let rc = crate::tu::stage_hop::switch_to_ex(LIVE.to as i32, true);
        if rc == crate::tu::stage_hop::HOP_BUSY && LIVE.waited < LIVE_WAIT {
            // a fighter is mid-grab or respawning: the rift holds its core over the screen a frame longer
            LIVE.waited += 1;
            LIVE.at = LIVE.at.saturating_add(1);
            LIVE.len = LIVE.len.saturating_add(1);
        } else if rc != 0 {
            eprintln!("transition: live stage hand-off to {} refused ({rc})", LIVE.to);
            LIVE.done = 2;
        } else {
            LIVE.done = 1;
        }
    }
    if LIVE.frame >= LIVE.len && LIVE.done != 0 {
        LIVE.phase = 0;
        LIVE.count = LIVE.count.wrapping_add(1);
    }
}

/// A hold freeze (KIND_HOLD) of at most `len` frames; the mod releases it (`hold_release`).
pub unsafe fn hold_begin(len: i32) -> i32 {
    if TRANSITION.phase != PHASE_IDLE || PENDING_SWAP >= 0 || PENDING_RELEASE != 0 || live_handoff_due() {
        return TAG_BUSY;
    }
    if crate::tu::stage_hop::check(-1) == crate::tu::stage_hop::HOP_NOT_GAMEPLAY {
        return TAG_NOT_GAMEPLAY;
    }
    freeze_begin(KIND_HOLD, -1, len, -1, -1);
    0
}

pub unsafe fn hold_release() -> i32 {
    if TRANSITION.phase != PHASE_FREEZE || TRANSITION.kind != KIND_HOLD {
        return TAG_BUSY;
    }
    PENDING_RELEASE = 1;
    0
}

/// The swap itself (`ftCommon_8007EFC8` with Wait as the entry), keeping each character's own percent.
unsafe fn swap(slot: i32) {
    if pl::tag_inplace() {
        return swap_inplace(slot);
    }
    let out_g = entity(slot, 0);
    let in_g = entity(slot, 1);
    if fighter(out_g).is_null() || fighter(in_g).is_null() {
        return;
    }
    let own = (*fighter(in_g)).dmg.x1830_percent;
    if (*fighter(out_g)).ground_or_air == GA_Ground {
        melee_fighter::tu::ftcommon::ftcommon_8007efc8(out_g, |g| melee_fighter::tu::ft_08a1::ft_8008A2BC(g));
    } else {
        melee_fighter::tu::ftcommon::ftcommon_8007efc8(out_g, |g| melee_fighter::tu::ftCo_Fall::ftCo_Fall_Enter(g));
    }
    let f = &mut *fighter(in_g);
    f.dmg.x1830_percent = own;
    pl::Player_SetHPByIndex(slot, f.is_sub_fighter() as i32, melee_core::ppc::fctiwz_f32(own));
    if std::env::var_os("MELEE_TAG_QUIET").is_none() {
        eprintln!("tag: slot {slot} {} -> {} at frame {}", TRANSITION.from_kind, TRANSITION.to_kind, LOGIC_FRAMES);
    }
}

/// The in-place prototype (`MELEE_TAG_INPLACE=1`, notes/envoy-tag-swap.md): spawn the benched character on this slot
/// as a sleeping sub-fighter, run the retail transform swap onto it (position, velocity, input, damage state...), then
/// free the outgoing fighter and bench its character and percent in plain statics. The slot owns one fighter object
/// between tags, so a character with its own sub-fighter (Ice Climbers, Zelda / Sheik) is not blocked by the tag.
unsafe fn swap_inplace(slot: i32) {
    let s = slot as usize;
    let p = &mut *pl::Player_GetPtrForSlot(slot);
    let out_idx = p.transformed[0] as usize;
    let free_idx = 1 - out_idx;
    let out_g = p.player_entity[out_idx];
    let ck_in = pl::TAG_BENCH_CK[s] as i32;
    if fighter(out_g).is_null() || ck_in < 0 {
        return;
    }
    if !p.player_entity[free_idx].is_null() {
        // the active character owns a sub-fighter (Nana): the prototype does not carry pairs yet
        eprintln!("tag: slot {slot} in-place swap refused: the entity slot is taken");
        return;
    }
    let t0 = std::time::Instant::now();
    let in_g = pl::tag_inplace_spawn(slot, free_idx, ck_in as CharacterKind);
    let t1 = std::time::Instant::now();
    if fighter(in_g).is_null() {
        return;
    }
    let own = pl::TAG_BENCH_PCT[s];
    let out_pct = (*fighter(out_g)).dmg.x1830_percent;
    let ck_out = p.ckind as i32;
    if (*fighter(out_g)).ground_or_air == GA_Ground {
        melee_fighter::tu::ftcommon::ftcommon_8007efc8(out_g, |g| melee_fighter::tu::ft_08a1::ft_8008A2BC(g));
    } else {
        melee_fighter::tu::ftcommon::ftcommon_8007efc8(out_g, |g| melee_fighter::tu::ftCo_Fall::ftCo_Fall_Enter(g));
    }
    let f = &mut *fighter(in_g);
    f.dmg.x1830_percent = own;
    pl::Player_SetHPByIndex(slot, f.is_sub_fighter() as i32, melee_core::ppc::fctiwz_f32(own));
    let t2 = std::time::Instant::now();
    pl::tag_inplace_free(slot, out_idx);
    // a fighter created mid-match starts with its input off (retail enables every entity at GO: Player_80031848)
    pl::Player_80031848(slot);
    let t3 = std::time::Instant::now();
    p.ckind = ck_in as CharacterKind;
    pl::TAG_BENCH_CK[s] = ck_out as i8;
    pl::TAG_BENCH_PCT[s] = out_pct;
    // wall-clock diagnostics stay local (never in a static the snapshot would compare)
    let us = [(t1 - t0).as_micros(), (t3 - t2).as_micros()];
    if std::env::var_os("MELEE_TAG_QUIET").is_none() {
        eprintln!("tag: slot {slot} {} -> {} at frame {} (in place: spawn {} us, despawn {} us, heap0 free {}, heap1 free {})",
            TRANSITION.from_kind, TRANSITION.to_kind, LOGIC_FRAMES, us[0], us[1], melee_runtime::tu::lbheap::lbHeap_Free(0),
            melee_runtime::tu::lbheap::lbHeap_Free(1));
    }
}

/// A new match: no transition carried over (the mask bit is the scene's; clear it if a match ended frozen).
pub unsafe fn reset() {
    if TRANSITION.phase != PHASE_IDLE {
        crate::tu::gmscene::gm_ClearDbPauseFlag(TRANSITION_PAUSE_BIT);
    }
    TRANSITION.phase = PHASE_IDLE;
    TRANSITION.slot = -1;
    PENDING_SWAP = -1;
    PENDING_RELEASE = 0;
    PENDING_QUICK = 0;
    STAGE_TO = -1;
    LIVE.phase = 0;
    LIVE.done = 0;
    ASSIST = [Assist { queued: 0, running: 0, frames: 0 }; 4];
    melee_fighter::hooks::ENVOY_ASSIST = [0; 4];
}

// ---- Envoy Assist Strike (envoy-tag-rethink.md direction 2): the partner jumps in beside the player, does one move
// and goes back to sleep; the player keeps control. The partner is the pair's sleeping sub-fighter (the default tag
// shape), woken WITHOUT the transform swap: `transformed` is untouched, so the player's entity stays the main one and
// a KO of the partner could never cost a stock (ftCo_800D34E0 loses a stock only for `Player_GetEntity`). Guards: it
// is intangible every frame, its own input is zeroed (melee_fighter `hooks::ENVOY_ASSIST`), and it is put back to
// sleep at the move's end (interruptible or a neutral state), after ASSIST_MAX frames, near a blast zone (before the
// death check can run), when the main is not in play, and at a new match. Everything is a static (snapshot state).

/// Assist moves: ground forward / up / down smash, air forward / up / down air.
pub const AS_FSMASH: i32 = 0;
pub const AS_USMASH: i32 = 1;
pub const AS_DSMASH: i32 = 2;
pub const AS_FAIR: i32 = 3;
pub const AS_UAIR: i32 = 4;
pub const AS_DAIR: i32 = 5;
/// Frames a strike lives at most; the margin inside a blast zone where the partner is put back to sleep.
pub const ASSIST_MAX: u16 = 150;
const ASSIST_MARGIN: f32 = 40.0;
/// Units behind the player the partner appears (along the player's facing).
const ASSIST_BEHIND: f32 = 6.0;
pub const TAG_UNSUPPORTED: i32 = -18;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Assist {
    /// Queued move + 1 (applied by `tick`), the running move + 1 (0: none), frames it has run.
    pub queued: i8,
    pub running: i8,
    pub frames: u16,
}
pub static mut ASSIST: [Assist; 4] = [Assist { queued: 0, running: 0, frames: 0 }; 4];
/// Strikes started this boot (presentation edge detect).
pub static mut ASSIST_COUNT: u32 = 0;

/// Ask for a strike by `slot`'s partner in direction `dir` (0 forward / none, 1 up, 2 down). The move follows the
/// player: a smash if the player is on the ground, an aerial if not. Returns the move (AS_*) or a refusal: busy (a
/// strike running or queued, a swap queued, a freeze), no partner, the in-place prototype, the player not in play.
pub unsafe fn assist(slot: i32, dir: i32) -> i32 {
    if !(0..4).contains(&slot) {
        return TAG_NOT_GAMEPLAY;
    }
    let a = ASSIST[slot as usize];
    if TRANSITION.phase != PHASE_IDLE || PENDING_SWAP >= 0 || PENDING_RELEASE != 0 || a.queued != 0 || a.running != 0 {
        return TAG_BUSY;
    }
    if pl::tag_inplace() {
        return TAG_UNSUPPORTED;
    }
    if partner_kind(slot) < 0 {
        return TAG_NO_PARTNER;
    }
    let f = fighter(entity(slot, 0));
    let g = entity(slot, 1);
    if f.is_null() || fighter(g).is_null() {
        return TAG_NOT_GAMEPLAY;
    }
    let m = (*f).motion_id as i32;
    if m <= 13 || (*fighter(g)).is_sleeping() == 0 {
        return TAG_NOT_ACTIONABLE;
    }
    let mv = dir.clamp(0, 2) + if (*f).ground_or_air == GA_Ground { 0 } else { 3 };
    ASSIST[slot as usize].queued = mv as i8 + 1;
    mv
}

/// Frames the strike of `slot` has run + 1 (0: none running).
pub unsafe fn assist_frames(slot: i32) -> i32 {
    if !(0..4).contains(&slot) {
        return 0;
    }
    let a = ASSIST[slot as usize];
    if a.running != 0 { a.frames as i32 + 1 } else { 0 }
}

/// Whether `slot`'s partner is out on a strike (Quick Tag waits for it).
pub unsafe fn assist_busy(slot: i32) -> bool {
    (0..4).contains(&slot) && (ASSIST[slot as usize].running != 0 || ASSIST[slot as usize].queued != 0)
}

/// End every Assist Strike running or queued (an Envoy stage switch: the partner goes back to the bench rather than
/// being placed on the new stage mid-move).
pub unsafe fn assist_end_all() {
    for slot in 0..4 {
        if assist_busy(slot) {
            assist_sleep(slot);
        }
    }
}

unsafe fn assist_sleep(slot: i32) {
    let _prof = melee_core::frameprof::Span::new(melee_core::frameprof::Kind::Fighter, || melee_core::frameprof::Text::new().s("Assist Strike: partner sleeps, slot ").n(slot as i64));
    let s = slot as usize;
    let g = entity(slot, 1);
    if !fighter(g).is_null() && (*fighter(g)).is_sleeping() == 0 {
        melee_fighter::tu::ftcolanim::ftco_800bfd04(g);
    }
    ASSIST[s] = Assist { queued: 0, running: 0, frames: 0 };
    melee_fighter::hooks::ENVOY_ASSIST[s] = 0;
}

/// Wake the partner beside the main and enter the move (between logic frames, as the swap).
unsafe fn assist_start(slot: i32, mv: i32) {
    let _prof = melee_core::frameprof::Span::new(melee_core::frameprof::Kind::Fighter, || melee_core::frameprof::Text::new().s("Assist Strike: partner wakes, slot ").n(slot as i64).s(" move ").n(mv as i64));
    use melee_fighter::tu as ft;
    let s = slot as usize;
    let main_g = entity(slot, 0);
    let g = entity(slot, 1);
    let (mf, pf) = (fighter(main_g), fighter(g));
    if mf.is_null() || pf.is_null() || (*pf).is_sleeping() == 0 {
        ASSIST[s].queued = 0;
        return;
    }
    ft::fighter::Fighter_UnkInitReset_80067C98(&mut *pf);
    ft::ftcommon::ftcommon_8007e2fc(&mut *pf);
    {
        let (m, p) = (&*mf, &mut *pf);
        p.cur_pos = m.cur_pos;
        p.cur_pos.x -= m.facing_dir * ASSIST_BEHIND;
        p.prev_pos = p.cur_pos;
        p.pos_delta = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
        p.facing_dir = m.facing_dir;
        p.ground_or_air = m.ground_or_air;
        p.x1968_jumpsUsed = m.x1968_jumpsUsed;
    }
    ft::ftchangeparam::ftco_800d105c(g);
    ft::ftcamera::ftcamera_80076064(&mut *pf);
    ft::ft_081b::ft_800849ec(&mut *mf, &mut *pf);
    ft::ft_081b::ft_80081c88(g, (*pf).x34_scale.y);
    if (*pf).ground_or_air == GA_Ground {
        ft::ft_08a1::ft_8008A2BC(g);
    } else {
        ft::ftCo_Fall::ftCo_Fall_Enter(g);
    }
    melee_fighter::hooks::ENVOY_ASSIST[s] = 1;
    let kind = (*pf).kind;
    match mv {
        AS_FSMASH => ft::ftCo_AttackS4::decideFighter(g, (*pf).facing_dir, 0.0),
        AS_USMASH => {
            if kind == Ft_Kind_Ness { ft::ftCo_AttackHi4::ext::ftNs_AttackHi4_Enter(g) } else { ft::ftCo_AttackHi4::doEnter(g) }
        }
        AS_DSMASH => {
            if kind == Ft_Kind_Ness { ft::ftCo_AttackLw4::ext::ftNs_AttackLw4_Enter(g) } else { ft::ftCo_AttackLw4::doEnter(g) }
        }
        AS_UAIR => ft::ftCo_AttackAir::ftCo_AttackAir_EnterFromMsid(g, ftCo_MS_AttackAirHi as i32),
        AS_DAIR => ft::ftCo_AttackAir::ftCo_AttackAir_EnterFromMsid(g, ftCo_MS_AttackAirLw as i32),
        _ => ft::ftCo_AttackAir::ftCo_AttackAir_EnterFromMsid(g, ftCo_MS_AttackAirF as i32),
    }
    ft::ftcoll::ftColl_8007B62C(g, 2);
    ASSIST[s] = Assist { queued: 0, running: mv as i8 + 1, frames: 0 };
    ASSIST_COUNT = ASSIST_COUNT.wrapping_add(1);
    if std::env::var_os("MELEE_TAG_QUIET").is_none() {
        eprintln!("assist: slot {slot} move {mv} kind {} at frame {}", kind as i32, LOGIC_FRAMES);
    }
}

/// Per logic frame (from `tick`): start queued strikes, keep running ones intangible, end them.
unsafe fn assist_tick() {
    for slot in 0..4i32 {
        let s = slot as usize;
        let a = ASSIST[s];
        if a.queued == 0 && a.running == 0 {
            continue;
        }
        let mf = fighter(entity(slot, 0));
        if mf.is_null() || (*mf).motion_id as i32 <= 13 {
            assist_sleep(slot);
            continue;
        }
        if a.queued != 0 {
            assist_start(slot, a.queued as i32 - 1);
            continue;
        }
        let g = entity(slot, 1);
        let pf = fighter(g);
        if pf.is_null() || (*pf).is_sleeping() != 0 {
            assist_sleep(slot);
            continue;
        }
        let p = &*pf;
        let m = p.motion_id as i32;
        let neutral = matches!(m as ftCommon_MotionState, ftCo_MS_Wait | ftCo_MS_Fall | ftCo_MS_FallF | ftCo_MS_FallB
            | ftCo_MS_Landing | ftCo_MS_LandingFallSpecial | ftCo_MS_LandingAirN | ftCo_MS_LandingAirF
            | ftCo_MS_LandingAirB | ftCo_MS_LandingAirHi | ftCo_MS_LandingAirLw);
        let (x, y) = (p.cur_pos.x, p.cur_pos.y);
        let near_edge = x < melee_world::tu_ext::Stage_GetBlastZoneLeftOffset() + ASSIST_MARGIN
            || x > melee_world::tu_ext::Stage_GetBlastZoneRightOffset() - ASSIST_MARGIN
            || y < melee_world::tu_ext::Stage_GetBlastZoneBottomOffset() + ASSIST_MARGIN
            || y > melee_world::tu_ext::Stage_GetBlastZoneTopOffset() - ASSIST_MARGIN;
        if (a.frames > 0 && (neutral || p.allow_interrupt() != 0)) || a.frames >= ASSIST_MAX || near_edge || m <= 13 {
            assist_sleep(slot);
            continue;
        }
        melee_fighter::tu::ftcoll::ftColl_8007B62C(g, 2);
        ASSIST[s].frames = a.frames + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every slot of the player table gets its fighter: Multi-Man's foes come into slots 4 and 5 (`gm_8016EDDC`), where
    /// the tag arrays, one entry per port, have none. A pair stays its port's own.
    #[test]
    fn the_foes_of_multi_man_are_created_beside_a_tag_pair() {
        static MADE: std::sync::Mutex<std::vec::Vec<(u8, i32, bool)>> = std::sync::Mutex::new(std::vec::Vec::new());
        fn create(a: *mut plAllocInfo) -> *mut HSD_GObj {
            let a = unsafe { &*a };
            MADE.lock().unwrap().push((a.slot, a.internal_id as i32, a.x6.b0() != 0));
            core::ptr::null_mut()
        }
        let kind = |ck| pl::tag_internal_kind(ck as i32);
        let foes = |slot: u8, ck| (slot, kind(ck), false);
        let run = |partner: i8| unsafe {
            pl::TAG_PARTNER_CK = [partner, -1, -1, -1];
            for (slot, ck) in [CKind_Fox, CKind_Mario, CKind_Luigi, CKind_Kirby, CKind_Captain, CKind_Donkey].into_iter().enumerate() {
                (*pl::Player_GetPtrForSlot(slot as i32)).ckind = ck;
                pl::Player_80031AD0(slot as i32);
            }
            (std::mem::take(&mut *MADE.lock().unwrap()), pl::TAG_SLOT)
        };
        unsafe { pl::ext::hook::Fighter_Create = Some(create) };
        let rest = [foes(1, CKind_Mario), foes(2, CKind_Luigi), foes(3, CKind_Kirby), foes(4, CKind_Captain), foes(5, CKind_Donkey)];
        let (made, tagged) = run(-1);
        assert_eq!((&made[..1], &made[1..], tagged), (&[foes(0, CKind_Fox)][..], &rest[..], [0; 4]));
        let (made, tagged) = run(CKind_Falco as i8);
        assert_eq!((&made[..2], &made[2..], tagged), (&[foes(0, CKind_Fox), (0, kind(CKind_Falco), true)][..], &rest[..], [1, 0, 0, 0]));
        unsafe {
            pl::ext::hook::Fighter_Create = None;
            pl::TAG_PARTNER_CK = [-1; 4];
        }
    }
}
