//! Port of src/melee/pl/player.c: the player table (`player_slots`), per-slot accessors, fighter
//! (entity) creation / teardown for a slot, and the TARGET_PC m-ex mapping setters.
//!
//! Data: `player_slots` and `ftMapping_list` are the crate's existing statics
//! (`crate::stale::PLAYER_SLOTS`, `crate::player::FT_MAPPING_LIST`), re-exported under the C names so
//! there is a single copy. `Player_CheckSlot` is HSD_ASSERTREPORT + `__assert`: an out-of-range
//! slot panics. Callees of unported TUs are `ext` hooks named like the C (unset: panics "TODO").
//! No float arithmetic (so no fused sites). `Player_SetFlagsAEBit1` is declared `u8` in C but has
//! no `return` (garbage in r3): it returns nothing here.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports, dead_code)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::hooks as h;
#[allow(unused_imports)]
use crate::stale::{player};
#[allow(unused_imports)]
use crate::types::*;
#[allow(unused_imports)]
use melee_world::pl::ftMapping_list as FT_MAPPING_LIST;
#[allow(unused_imports)]
use melee_world::pl::FT_MAPPING_INIT;
#[allow(unused_imports)]
use crate::player::{ent as ent_player, get_player_state, has_extra_fighter_id, human_or_cpu, mapping, poses};
use core::ffi::{c_char, c_void};
use core::ptr::null_mut;

use crate::stale::PLAYER_NUM_MAX;
use melee_types::*;

pub use crate::player::FT_MAPPING_LIST as ftMapping_list;
pub use crate::stale::FtMapping;
/// The plain table accessors live in `melee_world::pl` (the world TUs call them too).
pub use melee_world::pl::{
    Player_GetPlayerSlotType,
    Player_GetEntity,
    Player_LoadPlayerCoords,
    Player_GetTeam,
    Player_GetStocks,
    Player_GetEntityAtIndex,
    Player_GetPlayerCharacter,
    Player_GetPlayerId,
    Player_GetNametagSlotID,
    Player_GetPlayerState,
    Player_GetDamage,
    Player_GetMoreFlagsBit2,
    Player_GetRemainingHP,
    Player_800325C8,
    Player_GetCoins,
};
pub use crate::stale::PLAYER_SLOTS as player_slots;

// BEGIN EXT (callees of the C TU that live in unported TUs)
pub mod ext {
    #![allow(non_upper_case_globals, non_snake_case, unused_imports, dead_code)]
    use super::*;
    macro_rules! ext_fns {
        ($(fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $(=> $fb:expr)?;)*) => {
            pub mod hook {
                use super::*;
                $( pub static mut $name: Option<fn($($t),*) $(-> $r)?> = None; )*
            }
            $( #[allow(unreachable_code)] pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { hook::$name } {
                    Some(f) => f($($a),*),
                    None => { $( return $fb; )? #[allow(unreachable_code)] { melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")) } }
                }
            } )*
        };
    }
    ext_fns! {
    fn Fighter_Create(a0: *mut plAllocInfo) -> *mut HSD_GObj => unsafe { crate::tu::fighter::Fighter_Create(&*(a0 as *const _)) as _ };
    fn Fighter_FirstInitialize_80067A84() => unsafe { crate::tu::fighter::Fighter_FirstInitialize_80067A84(); };
    fn GenoDefine_InitKinds() => unsafe { let _ = crate::platform::GenoDefine_InitKinds(); };
    fn HSD_GObjFree(a0: *mut HSD_GObj);
    fn HSD_ObjAllocInit(a0: *mut HSD_ObjAllocData, a1: usize, a2: u32) => unsafe { melee_runtime::tu::objalloc::HSD_ObjAllocInit(a0 as _, a1 as _, a2 as _); };
    fn ft_80087AC0(a0: *mut HSD_GObj, a1: i32) => unsafe { let _ = crate::ft0877::ft_80087ac0(a0 as _, a1 as _); };
    fn ft_80087BAC(a0: *mut HSD_GObj, a1: i32) => unsafe { let _ = crate::ft0877::ft_80087bac(a0 as _, a1 as _); };
    fn ft_80087BC0(a0: *mut HSD_GObj, a1: i32) => unsafe { let _ = crate::ft0877::ft_80087bc0(a0 as _, a1 as _); };
    fn ft_80087BEC(a0: *mut HSD_GObj, a1: i32) => unsafe { let _ = crate::ft0877::ft_80087bec(a0 as _, a1 as _); };
    fn ftCo_800D4F24(a0: *mut HSD_GObj, a1: i32) => unsafe { crate::tu::ft_0d4d::ftCo_800D4F24(a0 as _, a1 as _); };
    fn ftCo_800D4FF4(a0: *mut HSD_GObj) => unsafe { crate::tu::ft_0d4d::ftCo_800D4FF4(a0 as _); };
    fn ftData_800855C8(a0: FighterKind, a1: u8) => unsafe { crate::tu::ftdata::ftData_800855C8(a0 as _, a1 as _); };
    fn ftData_8008578C(a0: i32, a1: u8) => unsafe { crate::tu::ftdata::ftData_8008578C(a0 as _, a1 as _); };
    fn ftDemo_CreateFighter(a0: *mut plAllocInfo2) -> *mut HSD_GObj => unsafe { crate::tu::ftdemo::ftdemo_create_fighter(&*(a0 as *const _)) as _ };
    fn ftDemo_SetArchiveData(a0: i32, a1: *mut HSD_Archive, a2: i32) => unsafe { crate::tu::ftdemo::ftdemo_set_archive_data(a0 as _, a1 as _, a2 as _); };
    fn ftDemo_SetFacingDirection(a0: *mut HSD_GObj, a1: f32) => unsafe { crate::tu::ftdemo::ftdemo_set_facing_direction(a0 as _, a1 as _); };
    fn ftKb_SpecialN_800EED50(a0: i32, a1: i32);
    fn ftLib_GetHipJObj(a0: *mut HSD_GObj) -> *mut HSD_JObj => unsafe { crate::ftlib::ftlib_gethipjobj(a0 as _) as _ };
    fn ftLib_SetPos(a0: *mut HSD_GObj, a1: *mut Vec3) => unsafe { let _ = crate::ftlib::ftlib_setpos(a0 as _, &*(a1 as *const _)); };
    fn ftLib_DisableInput(a0: *mut HSD_GObj) => unsafe { let _ = crate::ftlib::ftlib_disableinput(a0 as _); };
    fn ftLib_EnableInput(a0: *mut HSD_GObj) => unsafe { let _ = crate::ftlib::ftlib_enableinput(a0 as _); };
    fn ftLib_800869F8(a0: *mut HSD_GObj) -> f32 => unsafe { crate::ftlib::ftlib_800869f8(a0 as _) };
    fn ftLib_80086A4C(a0: *mut HSD_GObj, a1: f32) => unsafe { let _ = crate::ftlib::ftlib_80086a4c(a0 as _, a1 as _); };
    fn ftLib_GetCameraSubjectBonePos(a0: *mut HSD_GObj, a1: *mut Vec3) => unsafe { let _ = crate::ftlib::ftlib_getcamerasubjectbonepos(a0 as _, &mut *(a1 as *mut _)); };
    fn ftLib_IsCameraSubjectInBounds(a0: *mut HSD_GObj) -> bool => unsafe { crate::ftlib::ftlib_iscamerasubjectinbounds(a0 as _) };
    fn ftLib_80086F4C(a0: *mut HSD_GObj) -> bool => unsafe { crate::ftlib::ftlib_80086f4c(a0 as _) };
    fn ftLib_GetNameTagHeight(a0: *mut HSD_GObj) -> f32 => unsafe { crate::ftlib::ftlib_getnametagheight(a0 as _) };
    fn ftLib_IsSleeping(a0: *mut HSD_GObj) -> bool => unsafe { crate::ftlib::ftlib_issleeping(a0 as _) };
    fn ftLib_SetPercent(a0: *mut HSD_GObj, a1: i32) => unsafe { let _ = crate::ftlib::ftlib_setpercent(a0 as _, a1 as _); };
    fn ftLib_80087140(a0: *mut HSD_GObj) => unsafe { let _ = crate::ftlib::ftlib_80087140(a0 as _); };
    fn ftLib_GetLastAttackerSlot(a0: *mut HSD_GObj) -> i32 => unsafe { crate::ftlib::ftlib_getlastattackerslot(a0 as _) };
    fn ftLib_IsRebirth(a0: *mut HSD_GObj) -> bool => unsafe { crate::ftlib::ftlib_isrebirth(a0 as _) };
    fn ftLib_LoadKirbyHats(a0: u8) => unsafe { crate::tu::ftlib::ftlib_loadkirbyhats(a0 as _); };
    fn ftLib_GetKind(a0: *mut HSD_GObj) -> FighterKind => unsafe { crate::ftlib::get_kind(a0 as _) };
    fn ftLib_SetScale(a0: *mut HSD_GObj, a1: f32) => unsafe { let _ = crate::ftlib::set_scale(a0 as _, a1 as _); };
    fn gm_8016B168() -> bool;
    fn gm_8016C5C0(a0: i32) -> i32;
    fn gm_GetFrameCount() -> u32;
    fn ifStatus_802F69C0(a0: i32, a1: i32) => unsafe { melee_world::tu::ifstatus::ifStatus_802F69C0(a0 as _, a1 as _); };
    fn ifStatus_802F6AF8(a0: i32) => unsafe { melee_world::tu::ifstatus::ifStatus_802F6AF8(a0 as _); };
    fn ifStatus_802F6C04(a0: i32) => unsafe { melee_world::tu::ifstatus::ifStatus_802F6C04(a0 as _); };
    fn ifStatus_802F6D10(a0: i32) => unsafe { melee_world::tu::ifstatus::ifStatus_802F6D10(a0 as _); };
    fn ifStatus_802F6E1C(a0: i32) => unsafe { melee_world::tu::ifstatus::ifStatus_802F6E1C(a0 as _); };
    fn lbArchive_LoadSymbols(a0: *const c_char, a1: *mut c_void, a2: *const c_char, a3: i32) -> *mut HSD_Archive;
    fn lbDvd_IsPlanningSixSlot() -> i32 => unsafe { melee_runtime::tu::lbdvd::lbDvd_IsPlanningSixSlot() };
    fn pl_8003891C(a0: i32) => unsafe { crate::tu::plbonus::pl_8003891C(a0 as _); };
    fn pl_80038F10(a0: i32) => unsafe { let _ = crate::plbonus3::pl_80038f10(a0 as _); };
    fn plAttack_80037590() => unsafe { crate::tu::plattack::plAttack_80037590(); };
    fn plStale_InitAttackInstance() => { crate::tu::plstale::plStale_InitAttackInstance() };
    }
    /// `ScriptGame_ModValue(slot, field, base)` (TARGET_PC): the crate's `SCRIPT_MOD_VALUE` hook,
    /// vanilla-neutral (returns `base`) when none is installed.
    pub fn ScriptGame_ModValue(slot: i32, field: i32, base: f32) -> f32 {
        match unsafe { crate::hooks::SCRIPT_MOD_VALUE } {
            Some(f) => f(slot, field, base),
            None => base,
        }
    }
}
// END EXT

// ---- .data / .bss -------------------------------------------------------------------------------

pub static mut str_PdPmdat_start_of_data: [u8; 9] = *b"PdPm.dat\0";
pub static mut str_plLoadCommonData: [u8; 17] = *b"plLoadCommonData\0";

pub static mut Player_AllocData: HSD_ObjAllocData = unsafe { core::mem::zeroed() };
pub static mut pl_804D6470: *mut pl_804D6470_t = null_mut();

const SUB: usize = 2;

/// `hasExtraFighterId`
#[inline]
pub fn hasExtraFighterId(data: &FtMapping) -> bool {
    melee_core::ct!("hasExtraFighterId");
    data.extra_internal_id != -1
}

/// `Player_CheckSlot`: `HSD_ASSERTREPORT(102, 0, "cant get player struct! %d\n", slot)`
#[inline]
pub fn Player_CheckSlot(slot: i32) {
    melee_core::ct!("Player_CheckSlot");
    if slot < 0 || !(slot < Gm_Player_NumMax as i32) {
        panic!("src/melee/pl/player.c:102: cant get player struct! {}", slot);
    }
}

#[inline]
fn map(ckind: CharacterKind) -> &'static mut FtMapping {
    unsafe { &mut ftMapping_list[ckind as usize] }
}

/// `&player_slots[slot]` after `Player_CheckSlot(slot)`.
#[inline]
fn sp(slot: i32) -> &'static mut StaticPlayer {
    Player_CheckSlot(slot);
    unsafe { &mut player_slots[slot as usize] }
}

#[inline]
fn ent(p: &StaticPlayer, i: usize) -> *mut HSD_GObj {
    p.player_entity[p.transformed[i] as usize]
}

/// `Player_GetPtrForSlot`
pub fn Player_GetPtrForSlot(slot: i32) -> *mut StaticPlayer {
    melee_core::ct!("Player_GetPtrForSlot");
    Player_CheckSlot(slot);
    unsafe { &mut player_slots[slot as usize] as *mut StaticPlayer }
}

pub fn Player_80031790(slot: i32) {
    melee_core::ct!("Player_80031790");
    melee_core::referee_native!(Player_80031790, [I(slot)], v, Player_80031790(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    if player.pkind == Gm_PKind_Human || player.pkind == Gm_PKind_Cpu {
        for i in 0..SUB {
            if !ent(player, i).is_null() {
                ext::ftLib_DisableInput(ent(player, i));
            }
        }
    }
}

pub fn Player_80031848(slot: i32) {
    melee_core::ct!("Player_80031848");
    melee_core::referee_native!(Player_80031848, [I(slot)], v, Player_80031848(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    if player.pkind == Gm_PKind_Human || player.pkind == Gm_PKind_Cpu {
        for i in 0..SUB {
            if !ent(player, i).is_null() {
                ext::ftLib_EnableInput(ent(player, i));
            }
        }
    }
}

/// `func_8008688C_wrapper` (static)
fn func_8008688C_wrapper(player: &mut StaticPlayer) {
    if player.pkind == Gm_PKind_Human || player.pkind == Gm_PKind_Cpu {
        for i in 0..SUB {
            if !ent(player, i).is_null() {
                ext::ftLib_EnableInput(ent(player, i));
            }
        }
    }
}

pub fn Player_80031900() {
    melee_core::ct!("Player_80031900");
    melee_core::referee_native!(Player_80031900, [], v, Player_80031900()); // referee: entry hook (gen_entry_hooks.py)
    for slot in 0..Gm_Player_NumMax as i32 {
        let player = unsafe { &mut player_slots[slot as usize] };
        Player_CheckSlot(slot);
        func_8008688C_wrapper(player);
    }
}

pub fn Player_800319C4(slot: i32, arg1: bool) -> bool {
    melee_core::ct!("Player_800319C4");
    melee_core::referee_native!(Player_800319C4, [I(slot), I(arg1)], i, Player_800319C4(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    if arg1 {
        for i in 0..SUB {
            if ent(player, i).is_null() {
                return false;
            }
        }
        return true;
    }
    for i in 0..SUB {
        if !ent(player, i).is_null() {
            return false;
        }
    }
    true
}

pub fn Player_80031AD0(slot: i32) {
    melee_core::ct!("Player_80031AD0");
    melee_core::referee_native!(Player_80031AD0, [I(slot)], v, Player_80031AD0(slot)); // referee: entry hook (gen_entry_hooks.py)
    let mut first_struct: plAllocInfo = unsafe { core::mem::zeroed() };
    let mut second_struct: plAllocInfo = unsafe { core::mem::zeroed() };
    let player = sp(slot);
    // TARGET_PC: a tag pair (MELEE_TAG_PARTNER, melee_modes::tu::tag_swap) rides the Zelda / Sheik transform path:
    // the partner is this ckind's sub-fighter, created asleep beside the main one.
    tag_apply_partner(slot, player.ckind);

    // `offset_arr[ckind * sizeof(ftMapping)]` is `ftMapping_list[ckind].extra_internal_id`
    if map(player.ckind).extra_internal_id != -1 {
        player.flags.set_b2(1);
    }

    let mut internal_id: i32 = map(player.ckind).internal_id as i32;
    Player_CheckSlot(slot);

    first_struct.internal_id = internal_id as FighterKind;
    first_struct.slot = slot as u8;
    first_struct.x6.set_b0(0);
    first_struct.x6.set_has_transformation(0);
    first_struct.x5 = -1;

    player.player_entity[0] = ext::Fighter_Create(&mut first_struct);
    player.player_state = 2;

    let byte_check: i8 = map(player.ckind).extra_internal_id;
    internal_id = byte_check as i32;

    if byte_check != -1 {
        let has_transformation: i32 = map(player.ckind).has_transformation as i32;

        Player_CheckSlot(slot);

        second_struct.internal_id = internal_id as FighterKind;
        second_struct.slot = slot as u8;
        second_struct.x6.set_b0(1);
        second_struct.x6.set_has_transformation(has_transformation as u8);
        second_struct.x5 = -1;

        if unsafe { TAG_DEFER && TAG_SLOT[slot as usize] != 0 } {
            // TARGET_PC, Envoy only: the tag partner (asleep until the first tag) is created 30 logic frames later
            // (`tag_create_deferred`), so the fight's first tick does not also load and build it (zero-hitch.md)
            unsafe { TAG_DEFERRED[slot as usize] = Some(second_struct) };
        } else {
            player.player_entity[1] = ext::Fighter_Create(&mut second_struct);
        }

        if player.player_state != 1 {
            player.player_state = 2;
        }
    }

    if player.player_state == 2 {
        if let Some(f) = player.struct_func {
            unsafe { f(slot) };
        }
    }
}

/// TARGET_PC, Envoy: defer the tag partner's `Fighter_Create` out of the match's setup tick (set by
/// `envoy::match_begin` for an armed run only; vanilla and retail transforms never defer). Plain statics: snapshotted.
pub static mut TAG_DEFER: bool = false;
pub static mut TAG_DEFERRED: [Option<plAllocInfo>; 4] = [None; 4];

/// Create the deferred tag partners (asleep, entity 1), as `Player_80031AD0` would have. True if any was created.
pub fn tag_create_deferred() -> bool {
    let mut any = false;
    for slot in 0..4 {
        if let Some(mut info) = unsafe { TAG_DEFERRED[slot].take() } {
            let player = sp(slot as i32);
            if player.player_entity[0].is_null() {
                continue; // the slot was freed meanwhile
            }
            player.player_entity[1] = ext::Fighter_Create(&mut info);
            any = true;
        }
    }
    any
}

/// TARGET_PC: the tag partner character kind per port (-1 none), set at engine boot from `MELEE_TAG_PARTNER`.
pub static mut TAG_PARTNER_CK: [i8; 4] = [-1; 4];
/// TARGET_PC, Envoy rooms (waves of fighter foes): per slot, the character the slot comes back as in the next wave
/// (-1 none). Preloaded with the match's files (Player_80031CB0) so the respawn never reads the disc mid-match. Set by
/// melee_modes::tu::envoy at match begin; -1 for every retail match.
pub static mut ENVOY_WAVE_CK: [i8; 4] = [-1; 4];
/// TARGET_PC, Envoy gauntlets (back-to-back duels, envoy-items-design.md "Fights 2"): per slot, the characters that
/// follow ENVOY_WAVE_CK, in order (-1 ends the queue). Preloaded with ENVOY_WAVE_CK; melee_modes pops one into
/// ENVOY_WAVE_CK after each respawn, so every duel of a gauntlet is a new face. -1 for every retail match.
pub static mut ENVOY_WAVE_Q: [[i8; 3]; 4] = [[-1; 3]; 4];
/// The heap-1 gap a wave respawn needs for a new character's animation bank (the largest PlxxAJ.dat is under
/// 0x280000; Marth's is 0x1EEEC0) plus room for the fighter's other allocations.
const ENVOY_WAVE_BANK_ROOM: u32 = 0x30_0000;
/// Test knob MELEE_ENVOY_WAVE_OLD=1: the first respawn rules (no bank given back, one pass, the same next character
/// every wave), for before/after counts. Fixed per process.
pub fn envoy_wave_old_way() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var_os("MELEE_ENVOY_WAVE_OLD").is_some())
}
/// Beyond the bank file's own size: the fighter's other heap-1 allocations and the 32-byte rounding.
const ENVOY_WAVE_MARGIN: u32 = 0x4_0000;

/// Envoy rooms: replace `slot`'s (asleep, between a KO and its rebirth) main fighter with a new fighter of character
/// `ck`, created as the slot's main entity the way `Player_80031AD0` does, then free the old one. Refused (false) for a
/// slot or character with a sub-fighter (Ice Climbers, Zelda / Sheik, a tag pair), or a fighter that is awake.
pub fn envoy_wave_respawn(slot: i32, ck: CharacterKind) -> bool {
    let player = sp(slot);
    if map(ck).internal_id == -1 || map(ck).extra_internal_id != -1 || map(player.ckind).extra_internal_id != -1 {
        eprintln!("envoy: wave swap slot {slot}: no (a sub-fighter character, {} -> {})", player.ckind as i32, ck as i32);
        return false;
    }
    let out_idx = player.transformed[0] as usize;
    let free_idx = 1 - out_idx;
    let old = player.player_entity[out_idx];
    if old.is_null() || !player.player_entity[free_idx].is_null() || !ext::ftLib_IsSleeping(old) {
        eprintln!("envoy: wave swap slot {slot}: no (fighter null {} / partner slot taken {} / awake)", old.is_null(), !player.player_entity[free_idx].is_null());
        return false;
    }
    // the new character's animation bank loads into heap 1 at its Fighter_Create (it is not preloaded); with many
    // fighters in the match the heap can be too full and the allocation asserts (loop 3's three-foe pack). Other
    // fighters' banks are not touched; the old character's bank is given back after the swap (envoy_bank_release),
    // so the next wave has its room. Refuse unless the bank is resident or the heap's largest gap takes the biggest.
    let k = map(ck).internal_id as usize;
    let old_kind = map(player.ckind).internal_id as i32;
    let room = melee_runtime::tu::lbheap::lbHeap_LargestFree(1);
    if unsafe { crate::tu::ftdata::ftData_Table_Unk0[k].data.is_null() } {
        let bytes = crate::tu::ftdata::envoy_bank_bytes(k as i32) as u32;
        let need = if bytes == 0 { ENVOY_WAVE_BANK_ROOM } else { bytes + ENVOY_WAVE_MARGIN };
        if room < need {
            eprintln!("envoy: wave swap slot {slot}: no (heap 1 gap 0x{room:X} < 0x{need:X})");
            return false;
        }
    }
    // the in-place tag's shape (tag_inplace_spawn + the retail transform swap, which carry every field the rebirth
    // and the rest of the match expect), then the old fighter is freed, then its character's bank if unused
    let g = tag_inplace_spawn(slot, free_idx, ck);
    if g.is_null() {
        return false;
    }
    crate::tu::ftcommon::ftcommon_8007efc8(old, |g| crate::tu::ft_08a1::ft_8008A2BC(g));
    tag_inplace_free(slot, out_idx);
    if old_kind != k as i32 && !envoy_wave_old_way() && crate::tu::ftdata::envoy_bank_release(old_kind, old) {
        eprintln!(
            "envoy: wave respawn slot {slot}: bank of kind {old_kind} released, heap 1 largest gap 0x{room:X} -> 0x{:X}",
            melee_runtime::tu::lbheap::lbHeap_LargestFree(1)
        );
    }
    // the next wave brings back the character that fell before this one (never the one that just fell)
    if !envoy_wave_old_way() {
        unsafe { ENVOY_WAVE_CK[slot as usize] = player.ckind as i8 };
    }
    player.ckind = ck;
    // a fighter created mid-match starts with its input off (retail enables every entity at GO)
    Player_80031848(slot);
    true
}
/// TARGET_PC: whether a slot's sub-fighter this match is a tag partner (not a retail Zelda / Sheik or Nana).
pub static mut TAG_SLOT: [u8; 4] = [0; 4];

/// TARGET_PC: give `ckind` the configured partner of `slot` as its transform sub-fighter (`Player_MexSetPartner`),
/// unless the kind already owns one (Zelda, Sheik, the Ice Climbers, a define pair) or the partner is the same kind.
/// Only the four ports have pairs: Multi-Man's foes come into slots 4 and 5 too, which none of the TAG_ arrays has.
fn tag_apply_partner(slot: i32, ckind: CharacterKind) {
    if !(0..4).contains(&slot) {
        return;
    }
    let s = slot as usize;
    unsafe {
        TAG_SLOT[s] = 0;
        let pk = TAG_PARTNER_CK[s];
        if pk < 0 || pk as i32 == ckind as i32 {
            return;
        }
        if tag_inplace() {
            // the in-place prototype (notes/envoy-tag-swap.md): no sub-fighter; the partner is benched in TAG_BENCH_* and
            // spawned on this slot at the swap (its files were preloaded with the slot's: Player_80031CB0)
            if map(pk as CharacterKind).internal_id < 0 {
                return;
            }
            TAG_BENCH_CK[s] = pk;
            TAG_BENCH_PCT[s] = 0.0;
            TAG_SLOT[s] = 1;
            return;
        }
        let m = map(ckind);
        let pf = map(pk as CharacterKind).internal_id;
        if pf < 0 || map(pk as CharacterKind).extra_internal_id != -1 {
            return;
        }
        if m.extra_internal_id != -1 && !(m.has_transformation != 0 && TAG_MAPPED[ckind as usize] != 0) {
            return;
        }
        Player_MexSetPartner(ckind as i32, pf as i32);
        TAG_MAPPED[ckind as usize] = 1;
        TAG_SLOT[s] = 1;
    }
}
static mut TAG_MAPPED: [u8; 256] = [0; 256];

/// TARGET_PC, the in-place tag prototype (`MELEE_TAG_INPLACE=1`, notes/envoy-tag-swap.md): the benched character of each
/// slot (CharacterKind, -1 none) and its own percent. Plain statics: the snapshot covers them.
pub static mut TAG_BENCH_CK: [i8; 4] = [-1; 4];
pub static mut TAG_BENCH_PCT: [f32; 4] = [0.0; 4];

/// Whether the in-place tag prototype is on (fixed for the process).
pub fn tag_inplace() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_TAG_INPLACE").is_ok_and(|v| v.starts_with('1')))
}

/// The in-place prototype's spawn: `Fighter_Create` of character `ck` as `slot`'s sleeping sub-fighter in entity index
/// `idx` (the transform path's shape, so `ftCommon_8007EFC8` can wake it). Returns the new GObj.
pub fn tag_inplace_spawn(slot: i32, idx: usize, ck: CharacterKind) -> *mut HSD_GObj {
    let mut info: plAllocInfo = unsafe { core::mem::zeroed() };
    info.internal_id = map(ck).internal_id as FighterKind;
    info.slot = slot as u8;
    info.x6.set_b0(1);
    info.x6.set_has_transformation(1);
    info.x5 = -1;
    let g = ext::Fighter_Create(&mut info);
    sp(slot).player_entity[idx] = g;
    g
}

/// The in-place prototype's despawn of a sleeping fighter (`Player_80031EBC` for one entity).
pub fn tag_inplace_free(slot: i32, idx: usize) {
    let p = sp(slot);
    let g = p.player_entity[idx];
    if !g.is_null() {
        ext::HSD_GObjFree(g);
        p.player_entity[idx] = null_mut();
    }
}

/// The internal fighter kind of a character kind (-1 none).
pub fn tag_internal_kind(ck: i32) -> i32 {
    if ck < 0 { -1 } else { map(ck as CharacterKind).internal_id as i32 }
}

/// The extra (sub / transform) fighter kind a character owns (-1 none): Nana for Popo, Sheik for Zelda...
pub fn tag_extra_kind(ck: i32) -> i32 {
    if ck < 0 { -1 } else { map(ck as CharacterKind).extra_internal_id as i32 }
}

pub fn Player_80031CB0(kind: CharacterKind, color: u8) {
    melee_core::ct!("Player_80031CB0");
    melee_core::referee_native!(Player_80031CB0, [I(kind), I(color)], v, Player_80031CB0(kind, color)); // referee: entry hook (gen_entry_hooks.py)
    // TARGET_PC: make the Geno define's character-kind mapping before the preload asks for files
    ext::GenoDefine_InitKinds();
    if map(kind).internal_id != -1 {
        ext::ftData_800855C8(map(kind).internal_id as i32 as FighterKind, color);
    }
    if hasExtraFighterId(map(kind)) {
        ext::ftData_800855C8(map(kind).extra_internal_id as i32 as FighterKind, color);
    }
    // TARGET_PC, the in-place tag prototype: preload every configured partner with the match's files, so the swap's
    // Fighter_Create never reads the disc mid-match (the partner kinds are fixed for the match)
    // TARGET_PC, Envoy rooms: the next waves' characters (none outside a run)
    let queued = unsafe { ENVOY_WAVE_Q }.into_iter().flatten();
    for wk in unsafe { ENVOY_WAVE_CK }.into_iter().chain(queued) {
        if wk >= 0 && wk as i32 != kind as i32 && map(wk as CharacterKind).internal_id != -1 {
            ext::ftData_800855C8(map(wk as CharacterKind).internal_id as i32 as FighterKind, color);
        }
    }
    if tag_inplace() {
        for pk in unsafe { TAG_PARTNER_CK } {
            if pk >= 0 && pk as i32 != kind as i32 && map(pk as CharacterKind).internal_id != -1 {
                ext::ftData_800855C8(map(pk as CharacterKind).internal_id as i32 as FighterKind, color);
                if hasExtraFighterId(map(pk as CharacterKind)) {
                    ext::ftData_800855C8(map(pk as CharacterKind).extra_internal_id as i32 as FighterKind, color);
                }
            }
        }
    }
}

static mut hats_preloaded: bool = false;

pub fn Player_80031D2C(kind: CharacterKind, color: u8) {
    melee_core::ct!("Player_80031D2C");
    melee_core::referee_native!(Player_80031D2C, [I(kind), I(color)], v, Player_80031D2C(kind, color)); // referee: entry hook (gen_entry_hooks.py)
    // TARGET_PC: preload Kirby's hat archives once, before any fighter is set up
    unsafe {
        if !hats_preloaded && ext::lbDvd_IsPlanningSixSlot() == 0 {
            hats_preloaded = true;
            let _zh = melee_core::frameprof::Span::new(melee_core::frameprof::Kind::Note, || melee_core::frameprof::Text::new().s("preload: Kirby hats"));
            ext::ftLib_LoadKirbyHats(0);
        }
    }
    if map(kind).internal_id != -1 {
        ext::ftData_8008578C(map(kind).internal_id as i32, color);
    }
    if hasExtraFighterId(map(kind)) {
        ext::ftData_8008578C(map(kind).extra_internal_id as i32, color);
    }
}

pub fn Player_80031DA8(param_1: i32, param_2: i32) {
    melee_core::ct!("Player_80031DA8");
    melee_core::referee_native!(Player_80031DA8, [I(param_1), I(param_2)], v, Player_80031DA8(param_1, param_2)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftKb_SpecialN_800EED50(param_1, param_2);
}

pub fn Player_80031DC8(func_arg: unsafe extern "C" fn(i32, i32)) {
    melee_core::ct!("Player_80031DC8");
    melee_core::referee_native!(Player_80031DC8, [R(func_arg as *mut u8, "")], v, Player_80031DC8(func_arg)); // referee: entry hook (gen_entry_hooks.py)
    for slot in 0..Gm_Player_NumMax as i32 {
        Player_CheckSlot(slot);
        let p = unsafe { &mut player_slots[slot as usize] };
        if p.player_state != 0 {
            unsafe { func_arg(map(p.ckind).internal_id as i32, 0) };
            if hasExtraFighterId(map(p.ckind)) {
                unsafe { func_arg(map(p.ckind).extra_internal_id as i32, 0) };
            }
        }
    }
}

pub fn Player_80031EBC(slot: i32) {
    melee_core::ct!("Player_80031EBC");
    melee_core::referee_native!(Player_80031EBC, [I(slot)], v, Player_80031EBC(slot)); // referee: entry hook (gen_entry_hooks.py)
    Player_CheckSlot(slot);
    for i in 0..SUB {
        let player = unsafe { &mut player_slots[slot as usize] };
        if !ent(player, i).is_null() {
            if !ext::ftLib_IsSleeping(ent(player, i)) {
                ext::ftCo_800D4F24(ent(player, i), 1);
            }
            ext::HSD_GObjFree(ent(player, i));
        }
    }
}

pub fn Player_80031FB0(slot: i32, entity_index: i32) {
    melee_core::ct!("Player_80031FB0");
    melee_core::referee_native!(Player_80031FB0, [I(slot), I(entity_index)], v, Player_80031FB0(slot, entity_index)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let t = player.transformed[entity_index as usize] as usize;
    player.player_entity[t] = null_mut();

    if player.flags.b2() == 0 || Player_800319C4(slot, false) {
        player.player_state = 0;
    }
}

pub fn Player_80032070(slot: i32, bool_arg: bool) {
    melee_core::ct!("Player_80032070");
    melee_core::referee_native!(Player_80032070, [I(slot), I(bool_arg)], v, Player_80032070(slot, bool_arg)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);

    if !bool_arg {
        ext::ftCo_800D4FF4(ent(player, 0));

        if player.flags.b2() != 0
            && map(player.ckind).has_transformation == 0
            && ext::ftLib_IsSleeping(ent(player, 1))
        {
            ext::ftCo_800D4FF4(ent(player, 1));
        }

        ext::ifStatus_802F6E1C(slot);
        return;
    }

    if ext::ftLib_IsRebirth(ent(player, 0)) {
        ext::ftCo_800D4FF4(ent(player, 1));
    }
}

pub fn Player_8003219C(slot: i32) -> bool {
    melee_core::ct!("Player_8003219C");
    melee_core::referee_native!(Player_8003219C, [I(slot)], i, Player_8003219C(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    ext::ftLib_IsSleeping(ent(player, 0))
}

pub fn Player_8003221C(slot: i32) -> bool {
    melee_core::ct!("Player_8003221C");
    melee_core::referee_native!(Player_8003221C, [I(slot)], i, Player_8003221C(slot)); // referee: entry hook (gen_entry_hooks.py)
    if Player_GetPlayerState(slot) == 2 {
        let player = sp(slot);
        if !ext::ftLib_IsSleeping(ent(player, 0)) {
            return true;
        }
    }
    false
}



pub fn Player_SetPlayerCharacter(slot: i32, value: CharacterKind) {
    melee_core::ct!("Player_SetPlayerCharacter");
    melee_core::referee_native!(Player_SetPlayerCharacter, [I(slot), I(value)], v, Player_SetPlayerCharacter(slot, value)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).ckind = value;
}


pub fn Player_8003248C(slot: i32, arg1: i32) -> Gm_PKind {
    melee_core::ct!("Player_8003248C");
    melee_core::referee_native!(Player_8003248C, [I(slot), I(arg1)], i, Player_8003248C(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);

    if arg1 == 1 {
        if map(player.ckind).has_transformation == 0 {
            if player.pkind == Gm_PKind_Human || player.pkind == Gm_PKind_Cpu {
                return 1;
            }
        }
    }
    player.pkind
}

pub fn Player_SetSlottype(slot: i32, value: Gm_PKind) {
    melee_core::ct!("Player_SetSlottype");
    melee_core::referee_native!(Player_SetSlottype, [I(slot), I(value)], v, Player_SetSlottype(slot, value)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).pkind = value;
}


pub fn Player_80032610(slot: i32, arg1: i32) -> i8 {
    melee_core::ct!("Player_80032610");
    melee_core::referee_native!(Player_80032610, [I(slot), I(arg1)], i, Player_80032610(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let error_value: i32 = -1;
    let player = sp(slot);

    if arg1 == 0 {
        return map(player.ckind).internal_id;
    }
    if arg1 == 1 {
        return map(player.ckind).extra_internal_id;
    }
    error_value as i8
}


pub fn Player_80032768(slot: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_80032768");
    melee_core::referee_native!(Player_80032768, [I(slot), P(arg_vec, 12)], v, Player_80032768(slot, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe {
        player.player_poses.byIndex[player.transformed[0] as usize] = *arg_vec;
        player.player_poses.byIndex[player.transformed[1] as usize] = *arg_vec;
    }
}

pub fn Player_80032828(slot: i32, index: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_80032828");
    melee_core::referee_native!(Player_80032828, [I(slot), I(index), P(arg_vec, 12)], v, Player_80032828(slot, index, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { player.player_poses.byIndex[player.transformed[index as usize] as usize] = *arg_vec };
}

pub fn Player_800328D4(slot: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_800328D4");
    melee_core::referee_native!(Player_800328D4, [I(slot), P(arg_vec, 12)], v, Player_800328D4(slot, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    Player_CheckSlot(slot);

    unsafe {
        player.player_poses.byIndex[player.transformed[0] as usize] = *arg_vec;
        player.player_poses.byIndex[player.transformed[1] as usize] = *arg_vec;
    }

    for i in 0..SUB {
        if !ent(player, i).is_null() {
            ext::ftLib_80087140(ent(player, i));
        }
    }
}

pub fn Player_80032A04(slot: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_80032A04");
    melee_core::referee_native!(Player_80032A04, [I(slot), P(arg_vec, 12)], v, Player_80032A04(slot, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    Player_CheckSlot(slot);

    for i in 0..SUB {
        let player = unsafe { &mut player_slots[slot as usize] };
        unsafe { player.player_poses.byIndex[player.transformed[i] as usize] = *arg_vec };

        if !ent(player, i).is_null() {
            ext::ftLib_SetPos(ent(player, i), arg_vec);
        }
    }
}

pub fn Player_SetPlayerAndEntityFacingDirection(slot: i32, facing_dir: f32) {
    melee_core::ct!("Player_SetPlayerAndEntityFacingDirection");
    melee_core::referee_native!(Player_SetPlayerAndEntityFacingDirection, [I(slot), F(facing_dir)], v, Player_SetPlayerAndEntityFacingDirection(slot, facing_dir)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    for i in 0..SUB {
        player.facing_direction = facing_dir;
        if !ent(player, i).is_null() {
            ext::ftDemo_SetFacingDirection(ent(player, i), facing_dir);
        }
    }
}

pub fn Player_80032BB0(slot: i32) -> f32 {
    melee_core::ct!("Player_80032BB0");
    melee_core::referee_native!(Player_80032BB0, [I(slot)], f, Player_80032BB0(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let temp = ext::ftLib_800869F8(ent(player, 0));
    temp / player.model_scale
}

pub fn Player_SetScale(slot: i32, scale: f32) {
    melee_core::ct!("Player_SetScale");
    melee_core::referee_native!(Player_SetScale, [I(slot), F(scale)], v, Player_SetScale(slot, scale)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    player.model_scale = scale;
    for i in 0..SUB {
        if !ent(player, i).is_null() {
            ext::ftLib_SetScale(ent(player, i), scale);
        }
    }
}

pub fn Player_GetSpawnPlatformPos(slot: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_GetSpawnPlatformPos");
    melee_core::referee_native!(Player_GetSpawnPlatformPos, [I(slot), P(arg_vec, 12)], v, Player_GetSpawnPlatformPos(slot, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { *arg_vec = player.player_poses.byVecName.spawn_platform_final_pos };
}

pub fn Player_SetSpawnPlatformPos(slot: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_SetSpawnPlatformPos");
    melee_core::referee_native!(Player_SetSpawnPlatformPos, [I(slot), P(arg_vec, 12)], v, Player_SetSpawnPlatformPos(slot, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { player.player_poses.byVecName.spawn_platform_final_pos = *arg_vec };
}

pub fn Player_GetSomePos(slot: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_GetSomePos");
    melee_core::referee_native!(Player_GetSomePos, [I(slot), P(arg_vec, 12)], v, Player_GetSomePos(slot, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { *arg_vec = player.player_poses.byVecName.some_other_player_pos };
}

pub fn Player_SetSomePos(slot: i32, arg_vec: *mut Vec3) {
    melee_core::ct!("Player_SetSomePos");
    melee_core::referee_native!(Player_SetSomePos, [I(slot), P(arg_vec, 12)], v, Player_SetSomePos(slot, arg_vec)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { player.player_poses.byVecName.some_other_player_pos = *arg_vec };
}

pub fn Player_80032F30(slot: i32) -> i32 {
    melee_core::ct!("Player_80032F30");
    melee_core::referee_native!(Player_80032F30, [I(slot)], i, Player_80032F30(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk4E as i32
}

pub fn Player_80032FA4(slot: i32, arg: i32) {
    melee_core::ct!("Player_80032FA4");
    melee_core::referee_native!(Player_80032FA4, [I(slot), I(arg)], v, Player_80032FA4(slot, arg)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk4E = arg as i8;
}

pub fn Player_GetFacingDirection(slot: i32) -> f32 {
    melee_core::ct!("Player_GetFacingDirection");
    melee_core::referee_native!(Player_GetFacingDirection, [I(slot)], f, Player_GetFacingDirection(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).facing_direction
}

pub fn Player_SetFacingDirection(slot: i32, direction: f32) {
    melee_core::ct!("Player_SetFacingDirection");
    melee_core::referee_native!(Player_SetFacingDirection, [I(slot), F(direction)], v, Player_SetFacingDirection(slot, direction)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).facing_direction = direction;
}

pub fn Player_SetFacingDirectionConditional(slot: i32, b: bool, direction: f32) {
    melee_core::ct!("Player_SetFacingDirectionConditional");
    melee_core::referee_native!(Player_SetFacingDirectionConditional, [I(slot), I(b), F(direction)], v, Player_SetFacingDirectionConditional(slot, b, direction)); // referee: entry hook (gen_entry_hooks.py)
    if !b {
        sp(slot).facing_direction = direction;
    }
}

pub fn Player_GetCostumeId(slot: i32) -> u32 {
    melee_core::ct!("Player_GetCostumeId");
    melee_core::referee_native!(Player_GetCostumeId, [I(slot)], i, Player_GetCostumeId(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).costume_id as u32
}

pub fn Player_SetCostumeId(slot: i32, costume_id: i32) {
    melee_core::ct!("Player_SetCostumeId");
    melee_core::referee_native!(Player_SetCostumeId, [I(slot), I(costume_id)], v, Player_SetCostumeId(slot, costume_id)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).costume_id = costume_id as u8;
}

pub fn Player_GetControllerIndex(slot: i32) -> u8 {
    melee_core::ct!("Player_GetControllerIndex");
    sp(slot).sub_color as u8
}

pub fn Player_SetControllerIndex(slot: i32, controller_index: i8) {
    melee_core::ct!("Player_SetControllerIndex");
    sp(slot).sub_color = controller_index;
}


pub fn Player_SetTeam(slot: i32, team: i8) {
    melee_core::ct!("Player_SetTeam");
    melee_core::referee_native!(Player_SetTeam, [I(slot), I(team)], v, Player_SetTeam(slot, team)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).team = team as u8;
}


pub fn Player_SetPlayerId(slot: i32, player_id: i32) {
    melee_core::ct!("Player_SetPlayerId");
    sp(slot).pad_port = player_id as u8;
}

pub fn Player_GetCpuLevel(slot: i32) -> i32 {
    melee_core::ct!("Player_GetCpuLevel");
    melee_core::referee_native!(Player_GetCpuLevel, [I(slot)], i, Player_GetCpuLevel(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).cpu_level as i32
}

pub fn Player_SetPlayerAndEntityCpuLevel(slot: i32, cpu_level: i32) {
    melee_core::ct!("Player_SetPlayerAndEntityCpuLevel");
    melee_core::referee_native!(Player_SetPlayerAndEntityCpuLevel, [I(slot), I(cpu_level)], v, Player_SetPlayerAndEntityCpuLevel(slot, cpu_level)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    player.cpu_level = cpu_level as u8;
    for i in 0..SUB {
        if !ent(player, i).is_null() {
            ext::ft_80087BEC(ent(player, i), cpu_level);
        }
    }
}

pub fn Player_GetCpuType(slot: i32) -> i32 {
    melee_core::ct!("Player_GetCpuType");
    melee_core::referee_native!(Player_GetCpuType, [I(slot)], i, Player_GetCpuType(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).cpu_type as i32
}

pub fn Player_SetPlayerAndEntityCpuType(slot: i32, cpu_type: i32) {
    melee_core::ct!("Player_SetPlayerAndEntityCpuType");
    melee_core::referee_native!(Player_SetPlayerAndEntityCpuType, [I(slot), I(cpu_type)], v, Player_SetPlayerAndEntityCpuType(slot, cpu_type)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    player.cpu_type = cpu_type as u8;
    for i in 0..SUB {
        if !ent(player, i).is_null() {
            ext::ft_80087BC0(ent(player, i), cpu_type);
        }
    }
}

pub fn Player_GetHandicap(slot: i32) -> i32 {
    melee_core::ct!("Player_GetHandicap");
    melee_core::referee_native!(Player_GetHandicap, [I(slot)], i, Player_GetHandicap(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).handicap as i32
}

pub fn Player_SetHandicap(slot: i32, handicap: i8) {
    melee_core::ct!("Player_SetHandicap");
    melee_core::referee_native!(Player_SetHandicap, [I(slot), I(handicap)], v, Player_SetHandicap(slot, handicap)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).handicap = handicap as u8;
}

pub fn Player_GetUnk50(slot: i32) -> f32 {
    melee_core::ct!("Player_GetUnk50");
    melee_core::referee_native!(Player_GetUnk50, [I(slot)], f, Player_GetUnk50(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk50
}

pub fn Player_GetAttackRatio(slot: i32) -> f32 {
    melee_core::ct!("Player_GetAttackRatio");
    melee_core::referee_native!(Player_GetAttackRatio, [I(slot)], f, Player_GetAttackRatio(slot)); // referee: entry hook (gen_entry_hooks.py)
    let mut attack_ratio = sp(slot).attack_ratio;
    attack_ratio = ext::ScriptGame_ModValue(slot, 0, attack_ratio);
    attack_ratio
}

pub fn Player_SetAttackRatio(slot: i32, attack_ratio: f32) {
    melee_core::ct!("Player_SetAttackRatio");
    melee_core::referee_native!(Player_SetAttackRatio, [I(slot), F(attack_ratio)], v, Player_SetAttackRatio(slot, attack_ratio)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).attack_ratio = attack_ratio;
}

pub fn Player_GetDefenseRatio(slot: i32) -> f32 {
    melee_core::ct!("Player_GetDefenseRatio");
    melee_core::referee_native!(Player_GetDefenseRatio, [I(slot)], f, Player_GetDefenseRatio(slot)); // referee: entry hook (gen_entry_hooks.py)
    let mut defense_ratio = sp(slot).defense_ratio;
    defense_ratio = ext::ScriptGame_ModValue(slot, 1, defense_ratio);
    defense_ratio
}

pub fn Player_SetDefenseRatio(slot: i32, defense_ratio: f32) {
    melee_core::ct!("Player_SetDefenseRatio");
    melee_core::referee_native!(Player_SetDefenseRatio, [I(slot), F(defense_ratio)], v, Player_SetDefenseRatio(slot, defense_ratio)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).defense_ratio = defense_ratio;
}

pub fn Player_GetModelScale(slot: i32) -> f32 {
    melee_core::ct!("Player_GetModelScale");
    melee_core::referee_native!(Player_GetModelScale, [I(slot)], f, Player_GetModelScale(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).model_scale
}

pub fn Player_SetModelScale(slot: i32, model_scale: f32) {
    melee_core::ct!("Player_SetModelScale");
    melee_core::referee_native!(Player_SetModelScale, [I(slot), F(model_scale)], v, Player_SetModelScale(slot, model_scale)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).model_scale = model_scale;
}

pub fn Player_80033BB8(slot: i32) -> i32 {
    melee_core::ct!("Player_80033BB8");
    melee_core::referee_native!(Player_80033BB8, [I(slot)], i, Player_80033BB8(slot)); // referee: entry hook (gen_entry_hooks.py)
    ext::gm_8016C5C0(slot)
}


pub fn Player_GetP1Stock() -> i32 {
    melee_core::ct!("Player_GetP1Stock");
    melee_core::referee_native!(Player_GetP1Stock, [], i, Player_GetP1Stock()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { player_slots[0].stocks as i32 }
}

pub fn Player_SetStocks(slot: i32, stocks: i32) {
    melee_core::ct!("Player_SetStocks");
    melee_core::referee_native!(Player_SetStocks, [I(slot), I(stocks)], v, Player_SetStocks(slot, stocks)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).stocks = stocks as i8;
}

pub fn Player_LoseStock(slot: i32) {
    melee_core::ct!("Player_LoseStock");
    melee_core::referee_native!(Player_LoseStock, [I(slot)], v, Player_LoseStock(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    if player.stocks > 0 {
        player.stocks = player.stocks - 1;
    }
}


pub fn Player_SetCoins(slot: i32, current_coins: i32) {
    melee_core::ct!("Player_SetCoins");
    melee_core::referee_native!(Player_SetCoins, [I(slot), I(current_coins)], v, Player_SetCoins(slot, current_coins)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).current_coins = current_coins;
}

pub fn Player_GetTotalCoins(slot: i32) -> i32 {
    melee_core::ct!("Player_GetTotalCoins");
    melee_core::referee_native!(Player_GetTotalCoins, [I(slot)], i, Player_GetTotalCoins(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).total_coins
}

pub fn Player_SetTotalCoins(slot: i32, coins: i32) {
    melee_core::ct!("Player_SetTotalCoins");
    melee_core::referee_native!(Player_SetTotalCoins, [I(slot), I(coins)], v, Player_SetTotalCoins(slot, coins)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).total_coins = coins;
}

pub fn Player_GetUnk98(slot: i32) -> i32 {
    melee_core::ct!("Player_GetUnk98");
    melee_core::referee_native!(Player_GetUnk98, [I(slot)], i, Player_GetUnk98(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk98
}

pub fn Player_SetUnk98(slot: i32, unk98: i32) {
    melee_core::ct!("Player_SetUnk98");
    melee_core::referee_native!(Player_SetUnk98, [I(slot), I(unk98)], v, Player_SetUnk98(slot, unk98)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk98 = unk98;
}

pub fn Player_GetUnk9C(slot: i32) -> i32 {
    melee_core::ct!("Player_GetUnk9C");
    melee_core::referee_native!(Player_GetUnk9C, [I(slot)], i, Player_GetUnk9C(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk9C
}

pub fn Player_SetUnk9C(slot: i32, unk9C: i32) {
    melee_core::ct!("Player_SetUnk9C");
    melee_core::referee_native!(Player_SetUnk9C, [I(slot), I(unk9C)], v, Player_SetUnk9C(slot, unk9C)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk9C = unk9C;
}



pub fn Player_SwapTransformedStates(slot: i32, arg1: i32, arg2: i32) {
    melee_core::ct!("Player_SwapTransformedStates");
    melee_core::referee_native!(Player_SwapTransformedStates, [I(slot), I(arg1), I(arg2)], v, Player_SwapTransformedStates(slot, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let temp_r5 = player.transformed[arg1 as usize];
    player.transformed[arg1 as usize] = player.transformed[arg2 as usize];
    player.transformed[arg2 as usize] = temp_r5;
}


pub fn Player_SetHUDDamage(slot: i32, arg1: i32) {
    melee_core::ct!("Player_SetHUDDamage");
    melee_core::referee_native!(Player_SetHUDDamage, [I(slot), I(arg1)], v, Player_SetHUDDamage(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    Player_CheckSlot(slot);
    for i in 0..SUB {
        let player = unsafe { &mut player_slots[slot as usize] };
        unsafe { player.staminas.byIndex[player.transformed[i] as usize] = arg1 as i16 };
        if !ent(player, i).is_null() {
            ext::ftLib_SetPercent(ent(player, i), arg1);
        }
    }
}

pub fn Player_SetHPByIndex(slot: i32, arg1: i32, arg2: i32) {
    melee_core::ct!("Player_SetHPByIndex");
    melee_core::referee_native!(Player_SetHPByIndex, [I(slot), I(arg1), I(arg2)], v, Player_SetHPByIndex(slot, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { player.staminas.byIndex[player.transformed[arg1 as usize] as usize] = arg2 as i16 };
}

pub fn Player_GetOtherStamina(slot: i32) -> i32 {
    melee_core::ct!("Player_GetOtherStamina");
    melee_core::referee_native!(Player_GetOtherStamina, [I(slot)], i, Player_GetOtherStamina(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { player.staminas.byName.stamina as i32 }
}

pub fn Player_SetOtherStamina(slot: i32, stamina: i32) {
    melee_core::ct!("Player_SetOtherStamina");
    melee_core::referee_native!(Player_SetOtherStamina, [I(slot), I(stamina)], v, Player_SetOtherStamina(slot, stamina)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    unsafe { player.staminas.byName.stamina = stamina as i16 };
}



pub fn Player_SetMoreFlagsBit2(slot: i32, bit2: u8) {
    melee_core::ct!("Player_SetMoreFlagsBit2");
    melee_core::referee_native!(Player_SetMoreFlagsBit2, [I(slot), I(bit2)], v, Player_SetMoreFlagsBit2(slot, bit2)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.set_b2(bit2);
}

pub fn Player_GetMoreFlagsBit3(slot: i32) -> bool {
    melee_core::ct!("Player_GetMoreFlagsBit3");
    melee_core::referee_native!(Player_GetMoreFlagsBit3, [I(slot)], i, Player_GetMoreFlagsBit3(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.b3() != 0
}

pub fn Player_SetMoreFlagsBit3(slot: i32, bit3: u8) {
    melee_core::ct!("Player_SetMoreFlagsBit3");
    melee_core::referee_native!(Player_SetMoreFlagsBit3, [I(slot), I(bit3)], v, Player_SetMoreFlagsBit3(slot, bit3)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.set_b3(bit3);
}

pub fn Player_SetMoreFlagsBit4(slot: i32, bit4: u8) {
    melee_core::ct!("Player_SetMoreFlagsBit4");
    melee_core::referee_native!(Player_SetMoreFlagsBit4, [I(slot), I(bit4)], v, Player_SetMoreFlagsBit4(slot, bit4)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.set_b4(bit4);
}

pub fn Player_GetMoreFlagsBit4(slot: i32) -> bool {
    melee_core::ct!("Player_GetMoreFlagsBit4");
    melee_core::referee_native!(Player_GetMoreFlagsBit4, [I(slot)], i, Player_GetMoreFlagsBit4(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.b4() != 0
}

pub fn Player_GetMoreFlagsBit5(slot: i32) -> bool {
    melee_core::ct!("Player_GetMoreFlagsBit5");
    melee_core::referee_native!(Player_GetMoreFlagsBit5, [I(slot)], i, Player_GetMoreFlagsBit5(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.b5() != 0
}

pub fn Player_SetMoreFlagsBit5(slot: i32, bit5: u8) {
    melee_core::ct!("Player_SetMoreFlagsBit5");
    melee_core::referee_native!(Player_SetMoreFlagsBit5, [I(slot), I(bit5)], v, Player_SetMoreFlagsBit5(slot, bit5)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.set_b5(bit5);
}

/// `bool` is MSL `int`: the 2-bit field comes back as 0..=3
pub fn Player_GetMoreFlagsBit6(slot: i32) -> i32 {
    melee_core::ct!("Player_GetMoreFlagsBit6");
    melee_core::referee_native!(Player_GetMoreFlagsBit6, [I(slot)], i, Player_GetMoreFlagsBit6(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.b6() as i32
}

pub fn Player_SetMoreFlagsBit6(slot: i32, bit6: u8) {
    melee_core::ct!("Player_SetMoreFlagsBit6");
    melee_core::referee_native!(Player_SetMoreFlagsBit6, [I(slot), I(bit6)], v, Player_SetMoreFlagsBit6(slot, bit6)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.set_b6(bit6);
}

pub fn Player_GetFlagsAEBit0(slot: i32) -> u8 {
    melee_core::ct!("Player_GetFlagsAEBit0");
    melee_core::referee_native!(Player_GetFlagsAEBit0, [I(slot)], i, Player_GetFlagsAEBit0(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flagsAE.b0()
}

pub fn Player_SetFlagsAEBit0(slot: i32, bit0: u8) {
    melee_core::ct!("Player_SetFlagsAEBit0");
    melee_core::referee_native!(Player_SetFlagsAEBit0, [I(slot), I(bit0)], v, Player_SetFlagsAEBit0(slot, bit0)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flagsAE.set_b0(bit0);
}

pub fn Player_GetRemainingHPByIndex(slot: i32, index: i32) -> i32 {
    melee_core::ct!("Player_GetRemainingHPByIndex");
    melee_core::referee_native!(Player_GetRemainingHPByIndex, [I(slot), I(index)], i, Player_GetRemainingHPByIndex(slot, index)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let stamina: u32 = unsafe { player.staminas.byName.stamina as i32 as u32 };
    let result: i32 = unsafe {
        stamina.wrapping_sub(player.staminas.byIndex[player.transformed[index as usize] as usize] as i32 as u32) as i32
    };
    let mut result2 = result;
    if result < 0 {
        result2 = 0;
    }
    result2
}

pub fn Player_GetFalls(slot: i32) -> i32 {
    melee_core::ct!("Player_GetFalls");
    melee_core::referee_native!(Player_GetFalls, [I(slot)], i, Player_GetFalls(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);

    if map(player.ckind).extra_internal_id != -1 && map(player.ckind).has_transformation != 0 {
        return player.falls[player.transformed[0] as usize].wrapping_add(player.falls[player.transformed[1] as usize]);
    }

    player.falls[player.transformed[0] as usize]
}

pub fn Player_GetFallsByIndex(slot: i32, arg1: i32) -> i32 {
    melee_core::ct!("Player_GetFallsByIndex");
    melee_core::referee_native!(Player_GetFallsByIndex, [I(slot), I(arg1)], i, Player_GetFallsByIndex(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    player.falls[player.transformed[arg1 as usize] as usize]
}

pub fn Player_SetFalls(slot: i32, falls: i32) {
    melee_core::ct!("Player_SetFalls");
    melee_core::referee_native!(Player_SetFalls, [I(slot), I(falls)], v, Player_SetFalls(slot, falls)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    player.falls[player.transformed[0] as usize] = falls;
}

pub fn Player_SetFallsByIndex(slot: i32, index: i32, falls: i32) {
    melee_core::ct!("Player_SetFallsByIndex");
    melee_core::referee_native!(Player_SetFallsByIndex, [I(slot), I(index), I(falls)], v, Player_SetFallsByIndex(slot, index, falls)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    player.falls[player.transformed[index as usize] as usize] = falls;
}

pub fn Player_GetKOsByPlayerIndex(slot: i32, idx: i32) -> i32 {
    melee_core::ct!("Player_GetKOsByPlayerIndex");
    melee_core::referee_native!(Player_GetKOsByPlayerIndex, [I(slot), I(idx)], i, Player_GetKOsByPlayerIndex(slot, idx)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).kos_by_player[idx as usize] as i32
}

pub fn Player_UpdateKOsBySlot(slot: i32, bool_arg: bool, other_slot: i32) {
    melee_core::ct!("Player_UpdateKOsBySlot");
    melee_core::referee_native!(Player_UpdateKOsBySlot, [I(slot), I(bool_arg), I(other_slot)], v, Player_UpdateKOsBySlot(slot, bool_arg, other_slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);

    if !bool_arg {
        let kos = player.kos_by_player[other_slot as usize];

        if kos < u32::MAX {
            player.kos_by_player[other_slot as usize] = kos + 1;
        }

        if slot == other_slot {
            ext::ifStatus_802F6D10(other_slot);
        } else {
            if ext::gm_8016B168() {
                Player_CheckSlot(slot);
                Player_CheckSlot(other_slot);
                let other_player = unsafe { &mut player_slots[other_slot as usize] };

                let player_team: i32 = player.team as i32;
                let other_player_team: i32 = other_player.team as i32;
                if player_team == other_player_team {
                    ext::ifStatus_802F69C0(other_slot, slot);
                    return;
                }
            }

            ext::ifStatus_802F6AF8(other_slot);
        }
    }
}

pub fn Player_GetMatchFrameCount(slot: i32) -> u32 {
    melee_core::ct!("Player_GetMatchFrameCount");
    melee_core::referee_native!(Player_GetMatchFrameCount, [I(slot)], i, Player_GetMatchFrameCount(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).match_frame_count
}

pub fn Player_UpdateMatchFrameCount(slot: i32, condition: bool) {
    melee_core::ct!("Player_UpdateMatchFrameCount");
    melee_core::referee_native!(Player_UpdateMatchFrameCount, [I(slot), I(condition)], v, Player_UpdateMatchFrameCount(slot, condition)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    if !condition && player.match_frame_count.wrapping_add(0x10000) == 0xffff {
        player.match_frame_count = ext::gm_GetFrameCount();
    }
}

pub fn Player_GetSelfDestructs(slot: i32) -> u32 {
    melee_core::ct!("Player_GetSelfDestructs");
    sp(slot).self_destructs as u32
}

pub fn Player_SetSelfDestructs(slot: i32, self_destructs: u32) {
    melee_core::ct!("Player_SetSelfDestructs");
    if self_destructs > 0xffff || 0 > self_destructs as i32 {
        return;
    }
    let player = sp(slot);
    player.self_destructs = self_destructs as u16;
}

pub fn Player_IncSelfDestructs(slot: i32, condition: i32) {
    melee_core::ct!("Player_IncSelfDestructs");
    let player = sp(slot);
    if condition == 0 {
        let self_destructs = player.self_destructs;
        if self_destructs < 0xffff {
            player.self_destructs = player.self_destructs.wrapping_add(1);
            ext::ifStatus_802F6C04(slot);
        }
    }
}

pub fn Player_800353BC(slot: i32) -> bool {
    melee_core::ct!("Player_800353BC");
    melee_core::referee_native!(Player_800353BC, [I(slot)], i, Player_800353BC(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    player.player_state == 2 && player.flags.b0() != 0
}

pub fn Player_8003544C(slot: i32, condition: bool) -> bool {
    melee_core::ct!("Player_8003544C");
    melee_core::referee_native!(Player_8003544C, [I(slot), I(condition)], i, Player_8003544C(slot, condition)); // referee: entry hook (gen_entry_hooks.py)
    if !condition {
        let player = sp(slot);
        if player.player_state == 2 && player.flags.b0() != 0 {
            return true;
        }
    }
    false
}

/// `bool` is `int` in the C build: the whole value goes through the 1-bit store.
pub fn Player_SetFlagsBit0(slot: i32, bit0: i32) {
    melee_core::ct!("Player_SetFlagsBit0");
    melee_core::referee_native!(Player_SetFlagsBit0, [I(slot), I(bit0)], v, Player_SetFlagsBit0(slot, bit0)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.set_b0((bit0 & 1) as u8);
}


pub fn Player_SetNametagSlotID(slot: i32, nametag_slot_id: i32) {
    melee_core::ct!("Player_SetNametagSlotID");
    melee_core::referee_native!(Player_SetNametagSlotID, [I(slot), I(nametag_slot_id)], v, Player_SetNametagSlotID(slot, nametag_slot_id)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).nametag_slot_id = nametag_slot_id;
}

pub fn Player_GetFlagsBit1(slot: i32) -> i32 {
    melee_core::ct!("Player_GetFlagsBit1");
    melee_core::referee_native!(Player_GetFlagsBit1, [I(slot)], i, Player_GetFlagsBit1(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.b1() as i32
}

pub fn Player_SetFlagsBit1(slot: i32) {
    melee_core::ct!("Player_SetFlagsBit1");
    melee_core::referee_native!(Player_SetFlagsBit1, [I(slot)], v, Player_SetFlagsBit1(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.set_b1(1);
}

pub fn Player_UnsetFlagsBit1(slot: i32) {
    melee_core::ct!("Player_UnsetFlagsBit1");
    melee_core::referee_native!(Player_UnsetFlagsBit1, [I(slot)], v, Player_UnsetFlagsBit1(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.set_b1(0);
}

pub fn Player_GetFlagsBit3(slot: i32) -> i32 {
    melee_core::ct!("Player_GetFlagsBit3");
    melee_core::referee_native!(Player_GetFlagsBit3, [I(slot)], i, Player_GetFlagsBit3(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.b3() as i32
}

pub fn Player_SetFlagsBit3(slot: i32, bit3: u8) {
    melee_core::ct!("Player_SetFlagsBit3");
    melee_core::referee_native!(Player_SetFlagsBit3, [I(slot), I(bit3)], v, Player_SetFlagsBit3(slot, bit3)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.set_b3(bit3);
}

pub fn Player_GetFlagsBit4(slot: i32) -> i32 {
    melee_core::ct!("Player_GetFlagsBit4");
    melee_core::referee_native!(Player_GetFlagsBit4, [I(slot)], i, Player_GetFlagsBit4(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.b4() as i32
}

pub fn Player_GetFlagsBit5(slot: i32) -> u8 {
    melee_core::ct!("Player_GetFlagsBit5");
    melee_core::referee_native!(Player_GetFlagsBit5, [I(slot)], i, Player_GetFlagsBit5(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.is_metal()
}

pub fn Player_SetFlagsBit5(slot: i32, is_metal: u8) {
    melee_core::ct!("Player_SetFlagsBit5");
    melee_core::referee_native!(Player_SetFlagsBit5, [I(slot), I(is_metal)], v, Player_SetFlagsBit5(slot, is_metal)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.set_is_metal(is_metal);
}

pub fn Player_GetFlagsBit6(slot: i32) -> u8 {
    melee_core::ct!("Player_GetFlagsBit6");
    melee_core::referee_native!(Player_GetFlagsBit6, [I(slot)], i, Player_GetFlagsBit6(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.b6()
}

pub fn Player_SetFlagsBit6(slot: i32, bit6: u8) {
    melee_core::ct!("Player_SetFlagsBit6");
    melee_core::referee_native!(Player_SetFlagsBit6, [I(slot), I(bit6)], v, Player_SetFlagsBit6(slot, bit6)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.set_b6(bit6);
}

pub fn Player_GetFlagsBit7(slot: i32) -> u8 {
    melee_core::ct!("Player_GetFlagsBit7");
    melee_core::referee_native!(Player_GetFlagsBit7, [I(slot)], i, Player_GetFlagsBit7(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.b7()
}

pub fn Player_SetFlagsBit7(slot: i32, bit7: u8) {
    melee_core::ct!("Player_SetFlagsBit7");
    melee_core::referee_native!(Player_SetFlagsBit7, [I(slot), I(bit7)], v, Player_SetFlagsBit7(slot, bit7)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flags.set_b7(bit7);
}

pub fn Player_GetMoreFlagsBit0(slot: i32) -> bool {
    melee_core::ct!("Player_GetMoreFlagsBit0");
    melee_core::referee_native!(Player_GetMoreFlagsBit0, [I(slot)], i, Player_GetMoreFlagsBit0(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.b0() != 0
}

pub fn Player_GetMoreFlagsBit1(slot: i32) -> bool {
    melee_core::ct!("Player_GetMoreFlagsBit1");
    melee_core::referee_native!(Player_GetMoreFlagsBit1, [I(slot)], i, Player_GetMoreFlagsBit1(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.b1() != 0
}

pub fn Player_SetMoreFlagsBit1(slot: i32, bit1: u8) {
    melee_core::ct!("Player_SetMoreFlagsBit1");
    melee_core::referee_native!(Player_SetMoreFlagsBit1, [I(slot), I(bit1)], v, Player_SetMoreFlagsBit1(slot, bit1)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).more_flags.set_b1(bit1);
}

pub fn Player_GetUnk4D(slot: i32) -> i32 {
    melee_core::ct!("Player_GetUnk4D");
    melee_core::referee_native!(Player_GetUnk4D, [I(slot)], i, Player_GetUnk4D(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk4D as u8 as i32
}

pub fn Player_SetUnk4D(slot: i32, unk4D: i8) {
    melee_core::ct!("Player_SetUnk4D");
    melee_core::referee_native!(Player_SetUnk4D, [I(slot), I(unk4D)], v, Player_SetUnk4D(slot, unk4D)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk4D = unk4D;
}

pub fn Player_GetFlagsAEBit1(slot: i32) -> u8 {
    melee_core::ct!("Player_GetFlagsAEBit1");
    melee_core::referee_native!(Player_GetFlagsAEBit1, [I(slot)], i, Player_GetFlagsAEBit1(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flagsAE.b1()
}

/// Declared `u8` in C but falls off the end (no `return`).
pub fn Player_SetFlagsAEBit1(slot: i32, bit1: u8) {
    melee_core::ct!("Player_SetFlagsAEBit1");
    melee_core::referee_native!(Player_SetFlagsAEBit1, [I(slot), I(bit1)], v, Player_SetFlagsAEBit1(slot, bit1)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).flagsAE.set_b1(bit1);
}

pub fn Player_GetUnk4C(slot: i32) -> i32 {
    melee_core::ct!("Player_GetUnk4C");
    melee_core::referee_native!(Player_GetUnk4C, [I(slot)], i, Player_GetUnk4C(slot)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk4C as u8 as i32
}

pub fn Player_SetUnk4C(slot: i32, unk4C: u8) {
    melee_core::ct!("Player_SetUnk4C");
    melee_core::referee_native!(Player_SetUnk4C, [I(slot), I(unk4C)], v, Player_SetUnk4C(slot, unk4C)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk4C = unk4C as i8;
}

pub fn Player_80036058(slot: i32) -> bool {
    melee_core::ct!("Player_80036058");
    melee_core::referee_native!(Player_80036058, [I(slot)], i, Player_80036058(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    ext::ftLib_80086F4C(ent(player, 0))
}

pub fn Player_800360D8(slot: i32) -> f32 {
    melee_core::ct!("Player_800360D8");
    melee_core::referee_native!(Player_800360D8, [I(slot)], f, Player_800360D8(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    ext::ftLib_GetNameTagHeight(ent(player, 0))
}

pub fn Player_SetStructFunc(slot: i32, arg_func: *mut c_void) {
    melee_core::ct!("Player_SetStructFunc");
    let player = sp(slot);
    player.struct_func = unsafe { core::mem::transmute::<*mut c_void, Option<unsafe extern "C" fn(i32)>>(arg_func) };
}

pub fn Player_GetActionStats(slot: i32) -> *mut plActionStats {
    melee_core::ct!("Player_GetActionStats");
    melee_core::referee_native!(Player_GetActionStats, [I(slot)], p, Player_GetActionStats(slot)); // referee: entry hook (gen_entry_hooks.py)
    Player_CheckSlot(slot);
    unsafe { core::ptr::addr_of_mut!(player_slots[slot as usize].stale_moves.total_attack_count_struct) }
}

pub fn Player_GetStaleMoveTableIndexPtr(slot: i32) -> *mut StaleMoveTable {
    melee_core::ct!("Player_GetStaleMoveTableIndexPtr");
    melee_core::referee_native!(Player_GetStaleMoveTableIndexPtr, [I(slot)], p, Player_GetStaleMoveTableIndexPtr(slot)); // referee: entry hook (gen_entry_hooks.py)
    Player_CheckSlot(slot);
    unsafe { core::ptr::addr_of_mut!(player_slots[slot as usize].stale_moves) }
}

pub fn Player_GetUnk6A8Ptr(slot: i32) -> *mut pl_x5EC_t {
    melee_core::ct!("Player_GetUnk6A8Ptr");
    melee_core::referee_native!(Player_GetUnk6A8Ptr, [I(slot)], p, Player_GetUnk6A8Ptr(slot)); // referee: entry hook (gen_entry_hooks.py)
    Player_CheckSlot(slot);
    unsafe { core::ptr::addr_of_mut!(player_slots[slot as usize].stale_moves.x5EC) }
}

pub fn Player_GetStaleMoveTableIndexPtr2(slot: i32) -> *mut pl_StaleMoveTableExt_t {
    melee_core::ct!("Player_GetStaleMoveTableIndexPtr2");
    melee_core::referee_native!(Player_GetStaleMoveTableIndexPtr2, [I(slot)], p, Player_GetStaleMoveTableIndexPtr2(slot)); // referee: entry hook (gen_entry_hooks.py)
    Player_CheckSlot(slot);
    unsafe { core::ptr::addr_of_mut!(player_slots[slot as usize].stale_moves) as *mut pl_StaleMoveTableExt_t }
}

pub fn Player_80036394(slot: i32) -> FighterKind {
    melee_core::ct!("Player_80036394");
    melee_core::referee_native!(Player_80036394, [I(slot)], i, Player_80036394(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let entity = ent(player, 0);
    if !entity.is_null() {
        return ext::ftLib_GetKind(entity);
    }
    -1i32 as FighterKind
}

pub fn Player_80036428(slot: i32) -> i32 {
    melee_core::ct!("Player_80036428");
    melee_core::referee_native!(Player_80036428, [I(slot)], i, Player_80036428(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let entity = ent(player, 0);
    if !entity.is_null() {
        return ext::ftLib_GetLastAttackerSlot(entity);
    }
    6
}

pub fn Player_SetUnk45(slot: i32, unk45: i32) {
    melee_core::ct!("Player_SetUnk45");
    melee_core::referee_native!(Player_SetUnk45, [I(slot), I(unk45)], v, Player_SetUnk45(slot, unk45)); // referee: entry hook (gen_entry_hooks.py)
    sp(slot).unk45 = unk45 as u8;
}

pub fn Player_GetUnk45(slot: i32) -> u32 {
    melee_core::ct!("Player_GetUnk45");
    melee_core::referee_native!(Player_GetUnk45, [I(slot)], i, Player_GetUnk45(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    if player.pkind == Gm_PKind_Human {
        return player.unk45 as u32;
    }
    4
}

pub fn Player_UpdateJoystickCountByIndex(slot: i32, index: i32) {
    melee_core::ct!("Player_UpdateJoystickCountByIndex");
    melee_core::referee_native!(Player_UpdateJoystickCountByIndex, [I(slot), I(index)], v, Player_UpdateJoystickCountByIndex(slot, index)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let transformed = player.transformed[index as usize] as usize;
    player.joystick_direction_input_count[transformed] =
        player.joystick_direction_input_count[transformed].wrapping_add(1);
}

pub fn Player_GetJoystickCountByIndex(slot: i32, index: i32) -> i32 {
    melee_core::ct!("Player_GetJoystickCountByIndex");
    melee_core::referee_native!(Player_GetJoystickCountByIndex, [I(slot), I(index)], i, Player_GetJoystickCountByIndex(slot, index)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let transformed = player.transformed[index as usize] as usize;
    player.joystick_direction_input_count[transformed]
}

pub fn Player_800366DC(slot: i32, arg1: i32) {
    melee_core::ct!("Player_800366DC");
    melee_core::referee_native!(Player_800366DC, [I(slot), I(arg1)], v, Player_800366DC(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    for i in 0..SUB {
        if !ent(player, i).is_null() {
            ext::ft_80087AC0(ent(player, i), arg1);
        }
    }
}

pub fn Player_80036790(slot: i32, arg1: f32) {
    melee_core::ct!("Player_80036790");
    melee_core::referee_native!(Player_80036790, [I(slot), F(arg1)], v, Player_80036790(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    for i in 0..SUB {
        if !ent(player, i).is_null() {
            ext::ftLib_80086A4C(ent(player, i), arg1);
        }
    }
}

pub fn Player_80036844(slot: i32, arg1: i32) {
    melee_core::ct!("Player_80036844");
    melee_core::referee_native!(Player_80036844, [I(slot), I(arg1)], v, Player_80036844(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    for i in 0..SUB {
        if !ent(player, i).is_null() {
            ext::ft_80087BAC(ent(player, i), arg1);
        }
    }
}

pub fn Player_800368F8(slot: i32) -> bool {
    melee_core::ct!("Player_800368F8");
    melee_core::referee_native!(Player_800368F8, [I(slot)], i, Player_800368F8(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    ext::ftLib_IsCameraSubjectInBounds(ent(player, 0))
}

pub fn Player_80036978(slot: i32, pos: *mut Vec3) {
    melee_core::ct!("Player_80036978");
    melee_core::referee_native!(Player_80036978, [I(slot), P(pos, 12)], v, Player_80036978(slot, pos)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    ext::ftLib_GetCameraSubjectBonePos(ent(player, 0), pos);
}

pub fn Player_InitOrResetPlayer(slot: i32) {
    melee_core::ct!("Player_InitOrResetPlayer");
    melee_core::referee_native!(Player_InitOrResetPlayer, [I(slot)], v, Player_InitOrResetPlayer(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);

    player.player_state = 0;
    player.ckind = CKind_Mario;
    let t0 = player.transformed[0] as usize;
    let t1 = player.transformed[1] as usize;

    let zerofloat: f32 = 0.0;
    unsafe {
        let poses = &mut player.player_poses.byIndex;
        poses[t0].z = zerofloat;
        poses[t0].y = zerofloat;
        poses[t0].x = zerofloat;

        poses[t1].z = zerofloat;
        poses[t1].y = zerofloat;
        poses[t1].x = zerofloat;

        poses[2].z = zerofloat;
        poses[2].y = zerofloat;
        poses[2].x = zerofloat;
        poses[3].z = zerofloat;
        poses[3].y = zerofloat;
        poses[3].x = zerofloat;
    }

    player.costume_id = 0;
    player.pkind = Gm_PKind_NA;
    player.transformed[0] = 0;
    player.transformed[1] = 1;

    player.unk45 = 0;
    player.sub_color = 0;
    player.team = 0;
    player.pad_port = 0;
    player.cpu_level = 0;

    player.cpu_type = 4;

    player.handicap = 0;
    player.unk4C = 0;

    player.unk4D = 4;
    player.unk4E = -1;

    let onefloat: f32 = 1.0;
    player.unk50 = onefloat;
    player.attack_ratio = onefloat;
    player.defense_ratio = onefloat;
    player.model_scale = onefloat;

    unsafe {
        player.staminas.byIndex[player.transformed[0] as usize] = 0;
        player.staminas.byIndex[player.transformed[1] as usize] = 0;
        player.staminas.byIndex[2] = 0;
    }

    player.falls[player.transformed[0] as usize] = 0;
    player.falls[player.transformed[1] as usize] = 0;

    player.kos_by_player[0] = 0;
    player.kos_by_player[1] = 0;
    player.kos_by_player[2] = 0;
    player.kos_by_player[3] = 0;
    player.kos_by_player[4] = 0;
    player.kos_by_player[5] = 0;

    player.match_frame_count = u32::MAX;
    player.self_destructs = 0;
    player.stocks = 0;

    player.current_coins = 0;
    player.total_coins = 0;
    player.unk98 = 0;
    player.unk9C = 0;

    // `*transformed0` / `*transformed1` were read before the reset above (pointers to the bytes,
    // so these use the freshly reset 0 / 1)
    player.joystick_direction_input_count[player.transformed[0] as usize] = 0;
    player.joystick_direction_input_count[player.transformed[1] as usize] = 0;

    player.flags.set_b0(0);
    player.nametag_slot_id = 0;
    player.flags.set_b1(0);
    player.flags.set_b2(0);
    player.flags.set_b3(0);
    player.flags.set_b4(0);
    player.flags.set_is_metal(0);
    player.flags.set_b6(0);
    player.flags.set_b7(0);

    player.more_flags.set_b0(0);
    player.more_flags.set_b1(0);
    player.more_flags.set_b2(0);
    player.more_flags.set_b3(0);
    player.more_flags.set_b4(0);
    player.more_flags.set_b5(0);
    player.more_flags.set_b6(0);

    player.flagsAE.set_b0(0);
    player.flagsAE.set_b1(0);

    player.player_entity[player.transformed[0] as usize] = null_mut();
    player.player_entity[player.transformed[1] as usize] = null_mut();

    player.struct_func = None;
}

pub fn Player_80036CF0(slot: i32) {
    melee_core::ct!("Player_80036CF0");
    melee_core::referee_native!(Player_80036CF0, [I(slot)], v, Player_80036CF0(slot)); // referee: entry hook (gen_entry_hooks.py)
    Player_InitOrResetPlayer(slot);
    ext::pl_8003891C(slot);
}

pub fn Player_80036D24(slot: i32) {
    melee_core::ct!("Player_80036D24");
    melee_core::referee_native!(Player_80036D24, [I(slot)], v, Player_80036D24(slot)); // referee: entry hook (gen_entry_hooks.py)
    Player_InitOrResetPlayer(slot);
    ext::pl_80038F10(slot);
}

pub fn Player_InitAllPlayers() {
    melee_core::ct!("Player_InitAllPlayers");
    melee_core::referee_native!(Player_InitAllPlayers, [], v, Player_InitAllPlayers()); // referee: entry hook (gen_entry_hooks.py)
    ext::plStale_InitAttackInstance();
    ext::plAttack_80037590();

    for i in 0..Gm_Player_NumMax as i32 {
        Player_InitOrResetPlayer(i);
        ext::pl_8003891C(i);
    }
}

pub fn Player_80036DA4() {
    melee_core::ct!("Player_80036DA4");
    melee_core::referee_native!(Player_80036DA4, [], v, Player_80036DA4()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { ext::HSD_ObjAllocInit(&mut Player_AllocData, 8, 4) };
    ext::Fighter_FirstInitialize_80067A84();
}

pub fn Player_80036DD8() {
    melee_core::ct!("Player_80036DD8");
    melee_core::referee_native!(Player_80036DD8, [], v, Player_80036DD8()); // referee: entry hook (gen_entry_hooks.py)
    let mut sp8: *mut *mut c_void = null_mut();
    unsafe {
        ext::lbArchive_LoadSymbols(
            str_PdPmdat_start_of_data.as_ptr() as *const c_char,
            &mut sp8 as *mut *mut *mut c_void as *mut c_void,
            str_plLoadCommonData.as_ptr() as *const c_char,
            0,
        );
        pl_804D6470 = *sp8 as *mut pl_804D6470_t;
    }
}

pub fn Player_80036E20(ckind: CharacterKind, archive: *mut HSD_Archive, arg2: i32) {
    melee_core::ct!("Player_80036E20");
    melee_core::referee_native!(Player_80036E20, [I(ckind), R(archive, "HSD_Archive"), I(arg2)], v, Player_80036E20(ckind, archive, arg2)); // referee: entry hook (gen_entry_hooks.py)
    ext::ftDemo_SetArchiveData(map(ckind).internal_id as i32, archive, arg2);
    if map(ckind).extra_internal_id != -1 && map(ckind).has_transformation == 0 {
        ext::ftDemo_SetArchiveData(map(ckind).extra_internal_id as i32, archive, arg2);
    }
}

pub fn Player_80036EA0(slot: i32) -> *mut HSD_JObj {
    melee_core::ct!("Player_80036EA0");
    melee_core::referee_native!(Player_80036EA0, [I(slot)], p, Player_80036EA0(slot)); // referee: entry hook (gen_entry_hooks.py)
    let player = sp(slot);
    let entity = ent(player, 0);
    if !entity.is_null() {
        return ext::ftLib_GetHipJObj(entity);
    }
    null_mut()
}

pub fn Player_80036F34(slot: i32, arg1: i32) {
    melee_core::ct!("Player_80036F34");
    melee_core::referee_native!(Player_80036F34, [I(slot), I(arg1)], v, Player_80036F34(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let mut some_struct: plAllocInfo2 = unsafe { core::mem::zeroed() };
    let player = sp(slot);
    some_struct.internal_id = map(player.ckind).internal_id as i32 as FighterKind;
    some_struct.slot = slot as u8;
    some_struct.xC.set_has_transformation(0);
    some_struct.unk8 = arg1;
    some_struct.xC.set_b0(0);

    player.pkind = Gm_PKind_Demo;
    player.player_entity[0] = ext::ftDemo_CreateFighter(&mut some_struct);
    if map(player.ckind).extra_internal_id != -1 && map(player.ckind).has_transformation == 0 {
        some_struct.internal_id = map(player.ckind).extra_internal_id as i32 as FighterKind;
        some_struct.xC.set_has_transformation(1);
        player.player_entity[1] = ext::ftDemo_CreateFighter(&mut some_struct);
    }
}

pub fn Player_80037054(slot: i32, arg1: i32) {
    melee_core::ct!("Player_80037054");
    melee_core::referee_native!(Player_80037054, [I(slot), I(arg1)], v, Player_80037054(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let mut some_struct: plAllocInfo2 = unsafe { core::mem::zeroed() };
    let player = sp(slot);
    some_struct.internal_id = map(player.ckind).internal_id as i32 as FighterKind;
    some_struct.slot = slot as u8;
    some_struct.xC.set_has_transformation(0);
    some_struct.unk8 = arg1;
    some_struct.xC.set_b0(1);

    player.pkind = Gm_PKind_Demo;
    player.player_entity[0] = ext::ftDemo_CreateFighter(&mut some_struct);
    if map(player.ckind).extra_internal_id != -1 && map(player.ckind).has_transformation == 0 {
        some_struct.internal_id = map(player.ckind).extra_internal_id as i32 as FighterKind;
        some_struct.xC.set_has_transformation(1);
        player.player_entity[1] = ext::ftDemo_CreateFighter(&mut some_struct);
    }
}

/// TARGET_PC: m-ex character kind `ckind` plays fighter kind `fkind`.
pub fn Player_MexSetMapping(ckind: i32, fkind: i32) {
    melee_core::ct!("Player_MexSetMapping");
    let m = map(ckind as CharacterKind);
    m.internal_id = fkind as i8;
    m.extra_internal_id = -1;
    m.has_transformation = 0;
}

/// TARGET_PC: a Zelda / Sheik template define pair: `ckind` also owns the partner sub-fighter.
pub fn Player_MexSetPartner(ckind: i32, partner_fkind: i32) {
    melee_core::ct!("Player_MexSetPartner");
    let m = map(ckind as CharacterKind);
    m.extra_internal_id = partner_fkind as i8;
    m.has_transformation = 1;
}

/// TARGET_PC: every scene begins without fighters.
pub fn Player_ForgetEntities() {
    melee_core::ct!("Player_ForgetEntities");
    for slot in 0..Gm_Player_NumMax as usize {
        for i in 0..SUB {
            unsafe { player_slots[slot].player_entity[i] = null_mut() };
        }
    }
}

// ---- folded from player.rs (consolidation steps 21/22) ----
/// `Player_80031790`.
pub fn player_80031790(slot: i32) {
    melee_core::ct!("player_80031790");
    melee_core::referee_native!(Player_80031790, [I(slot)], v, player_80031790(slot)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    if human_or_cpu(p) {
        for i in 0..2 {
            let e = ent_player(p, i);
            if !e.is_null() {
                h::ftlib_disableinput(e);
            }
        }
    }
}

/// `func_8008688C_wrapper` (static).
pub fn func_8008688c_wrapper(p: &StaticPlayer) {
    melee_core::ct!("func_8008688c_wrapper");
    if human_or_cpu(p) {
        for i in 0..2 {
            let e = ent_player(p, i);
            if !e.is_null() {
                h::ftlib_enableinput(e);
            }
        }
    }
}

/// `Player_80031848`.
pub fn player_80031848(slot: i32) {
    melee_core::ct!("player_80031848");
    melee_core::referee_native!(Player_80031848, [I(slot)], v, player_80031848(slot)); // referee: entry hook (gen_entry_hooks.py)
    func_8008688c_wrapper(player(slot));
}

/// `Player_80031900`.
pub fn player_80031900() {
    melee_core::ct!("player_80031900");
    melee_core::referee_native!(Player_80031900, [], v, player_80031900()); // referee: entry hook (gen_entry_hooks.py)
    for slot in 0..PLAYER_NUM_MAX as i32 {
        func_8008688c_wrapper(player(slot));
    }
}

/// `Player_800319C4(slot, arg1)`: arg1 -> both entities exist; !arg1 -> neither does.
pub fn player_800319c4(slot: i32, arg1: i32) -> bool {
    melee_core::ct!("player_800319c4");
    melee_core::referee_native!(Player_800319C4, [I(slot), I(arg1)], i, player_800319c4(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    if arg1 != 0 {
        return (0..2).all(|i| !ent_player(p, i).is_null());
    }
    (0..2).all(|i| ent_player(p, i).is_null())
}

/// `Player_80031DA8`.
pub fn player_80031da8(a: i32, b: i32) {
    melee_core::ct!("player_80031da8");
    melee_core::referee_native!(Player_80031DA8, [I(a), I(b)], v, player_80031da8(a, b)); // referee: entry hook (gen_entry_hooks.py)
    h::ftkb_specialn_800eed50(a, b);
}

/// `Player_80031DC8(func)`.
pub fn player_80031dc8(mut func: impl FnMut(i32, i32)) {
    melee_core::ct!("player_80031dc8");
    for slot in 0..PLAYER_NUM_MAX as i32 {
        let p = player(slot);
        if p.player_state != 0 {
            let mp = *mapping(p.ckind);
            func(mp.internal_id as i32, 0);
            if has_extra_fighter_id(&mp) {
                func(mp.extra_internal_id as i32, 0);
            }
        }
    }
}

/// `Player_80031EBC`.
pub fn player_80031ebc(slot: i32) {
    melee_core::ct!("player_80031ebc");
    melee_core::referee_native!(Player_80031EBC, [I(slot)], v, player_80031ebc(slot)); // referee: entry hook (gen_entry_hooks.py)
    for i in 0..2 {
        let p = player(slot);
        let e = ent_player(p, i);
        if !e.is_null() {
            if !h::ftlib_issleeping(e) {
                h::ftco_800d4f24(ent_player(p, i), 1);
            }
            h::hsd_gobj_free(ent_player(p, i));
        }
    }
}

/// `Player_80031FB0`.
pub fn player_80031fb0(slot: i32, entity_index: i32) {
    melee_core::ct!("player_80031fb0");
    melee_core::referee_native!(Player_80031FB0, [I(slot), I(entity_index)], v, player_80031fb0(slot, entity_index)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    let t = p.transformed[entity_index as usize] as usize;
    p.player_entity[t] = core::ptr::null_mut();
    if p.flags.b2() == 0 || player_800319c4(slot, 0) {
        player(slot).player_state = 0;
    }
}

/// `Player_80032070`.
pub fn player_80032070(slot: i32, bool_arg: i32) {
    melee_core::ct!("player_80032070");
    melee_core::referee_native!(Player_80032070, [I(slot), I(bool_arg)], v, player_80032070(slot, bool_arg)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    if bool_arg == 0 {
        h::ftco_800d4ff4(ent_player(p, 0));
        if p.flags.b2() != 0 && mapping(p.ckind).has_transformation == 0 && h::ftlib_issleeping(ent_player(p, 1)) {
            h::ftco_800d4ff4(ent_player(p, 1));
        }
        h::ifstatus_802f6e1c(slot);
        return;
    }
    if h::ftlib_isrebirth(ent_player(p, 0)) {
        h::ftco_800d4ff4(ent_player(p, 1));
    }
}

/// `Player_8003219C`.
pub fn player_8003219c(slot: i32) -> bool {
    melee_core::ct!("player_8003219c");
    melee_core::referee_native!(Player_8003219C, [I(slot)], i, player_8003219c(slot)); // referee: entry hook (gen_entry_hooks.py)
    h::ftlib_issleeping(ent_player(player(slot), 0))
}

/// `Player_8003221C`.
pub fn player_8003221c(slot: i32) -> bool {
    melee_core::ct!("player_8003221c");
    melee_core::referee_native!(Player_8003221C, [I(slot)], i, player_8003221c(slot)); // referee: entry hook (gen_entry_hooks.py)
    get_player_state(slot) == 2 && !h::ftlib_issleeping(ent_player(player(slot), 0))
}

/// `Player_8003248C` over the real mapping table (the night-1 form is `stale::slot_type_for`).
pub fn player_8003248c(slot: i32, arg1: i32) -> Gm_PKind {
    melee_core::ct!("player_8003248c");
    melee_core::referee_native!(Player_8003248C, [I(slot), I(arg1)], i, player_8003248c(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    crate::stale::slot_type_for(slot, arg1 == 1, mapping(p.ckind).has_transformation != 0)
}

/// `Player_800325C8(kind, b)`.
pub fn player_800325c8(kind: CharacterKind, b: i32) -> i8 {
    melee_core::ct!("player_800325c8");
    melee_core::referee_native!(Player_800325C8, [I(kind), I(b)], i, player_800325c8(kind, b)); // referee: entry hook (gen_entry_hooks.py)
    if b == 0 {
        mapping(kind).internal_id
    } else if b == 1 {
        mapping(kind).extra_internal_id
    } else {
        -1
    }
}

/// `Player_80032610(slot, arg1)`.
pub fn player_80032610(slot: i32, arg1: i32) -> i8 {
    melee_core::ct!("player_80032610");
    melee_core::referee_native!(Player_80032610, [I(slot), I(arg1)], i, player_80032610(slot, arg1)); // referee: entry hook (gen_entry_hooks.py)
    player_800325c8(player(slot).ckind, arg1)
}

/// `Player_80032768`.
pub fn player_80032768(slot: i32, v: &Vec3) {
    melee_core::ct!("player_80032768");
    melee_core::referee_native!(Player_80032768, [I(slot), P(v as *const _ as *const u8, 12)], v, player_80032768(slot, v)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    let (a, b) = (p.transformed[0] as usize, p.transformed[1] as usize);
    poses(p)[a] = *v;
    poses(p)[b] = *v;
}

/// `Player_80032828`.
pub fn player_80032828(slot: i32, index: i32, v: &Vec3) {
    melee_core::ct!("player_80032828");
    melee_core::referee_native!(Player_80032828, [I(slot), I(index), P(v as *const _ as *const u8, 12)], v, player_80032828(slot, index, v)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    let t = p.transformed[index as usize] as usize;
    poses(p)[t] = *v;
}

/// `Player_800328D4`.
pub fn player_800328d4(slot: i32, v: &Vec3) {
    melee_core::ct!("player_800328d4");
    melee_core::referee_native!(Player_800328D4, [I(slot), P(v as *const _ as *const u8, 12)], v, player_800328d4(slot, v)); // referee: entry hook (gen_entry_hooks.py)
    player_80032768(slot, v);
    let p = player(slot);
    for i in 0..2 {
        let e = ent_player(p, i);
        if !e.is_null() {
            h::ftlib_80087140(e);
        }
    }
}

/// `Player_80032A04`.
pub fn player_80032a04(slot: i32, v: &Vec3) {
    melee_core::ct!("player_80032a04");
    melee_core::referee_native!(Player_80032A04, [I(slot), P(v as *const _ as *const u8, 12)], v, player_80032a04(slot, v)); // referee: entry hook (gen_entry_hooks.py)
    for i in 0..2 {
        let p = player(slot);
        let t = p.transformed[i] as usize;
        poses(p)[t] = *v;
        let e = ent_player(p, i);
        if !e.is_null() {
            h::ftlib_setpos(e, v);
        }
    }
}

/// `Player_80032BB0`.
pub fn player_80032bb0(slot: i32) -> f32 {
    melee_core::ct!("player_80032bb0");
    melee_core::referee_native!(Player_80032BB0, [I(slot)], f, player_80032bb0(slot)); // referee: entry hook (gen_entry_hooks.py)
    let p = player(slot);
    let t = h::ftlib_800869f8(ent_player(p, 0));
    t / p.model_scale
}

/// `Player_80032F30` (unk4E, s8 sign-extended).
pub fn player_80032f30(slot: i32) -> i32 {
    melee_core::ct!("player_80032f30");
    melee_core::referee_native!(Player_80032F30, [I(slot)], i, player_80032f30(slot)); // referee: entry hook (gen_entry_hooks.py)
    player(slot).unk4E as i32
}

/// `Player_80032FA4`.
pub fn player_80032fa4(slot: i32, arg: i32) {
    melee_core::ct!("player_80032fa4");
    melee_core::referee_native!(Player_80032FA4, [I(slot), I(arg)], v, player_80032fa4(slot, arg)); // referee: entry hook (gen_entry_hooks.py)
    player(slot).unk4E = arg as i8;
}

/// `Player_80033BB8`.
pub fn player_80033bb8(slot: i32) -> i32 {
    melee_core::ct!("player_80033bb8");
    melee_core::referee_native!(Player_80033BB8, [I(slot)], i, player_80033bb8(slot)); // referee: entry hook (gen_entry_hooks.py)
    h::gm_8016c5c0(slot)
}
