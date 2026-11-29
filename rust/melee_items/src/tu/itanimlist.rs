//! Native port of src/melee/it/itanimlist.c: the item animation-script commands (opcodes 10..25 of
//! an item's `x524_cmd` stream: effects, hitboxes, throw flags, colour overlays), the dispatcher
//! `it_802799E4` and the colour-overlay helpers. Callees in other TUs go through `ext`. Checked
//! against the C (the whole TU, shipping contraction) by tests/tu_itanimlist.rs.
//!
//! Script model. A command word is the 4 raw file bytes, big-endian, in the first 4 bytes of one
//! `CmdUnion` element (`cmd->u` steps by `size_of::<CmdUnion>()`, 8 natively). Bitfield members are
//! read through melee_types' GameCube-order accessors, which decode those bytes MSB first. The C's
//! raw `*(u16*)` / `*(s16*)` / `*(u32*)` reads of a word are big-endian reads of the same bytes
//! (what the PPC build sees), so [`rd_u16`], [`rd_s16`] and [`rd_u32`] swap; single bytes are
//! read as they are. The one place the C steps by something other than a word is
//! `it_8027978C`'s `(CmdUnion*) (ptr + 1)` with `ptr` an `itAnimlistCmdUnk*` (4 bytes): on the
//! console that is the next word, so it is `u.add(1)` here (the oracle compiles the C with that one
//! expression replaced the same way).
//!
//! Float math: `0.003906f * int` products and `xC3C * (damage * xC40)` only; no fused sites.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_imports)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::helpers::COLLIDE_CEILING_MASK;
#[allow(unused_imports)]
use crate::itlib::it_8026b724;
#[allow(unused_imports)]
use crate::itlib::it_8026b73c;
#[allow(unused_imports)]
use crate::itlib::it_8026bb88;
#[allow(unused_imports)]
use crate::itlib::it_8026bbcc;
#[allow(unused_imports)]
use crate::itlib::it_802714c0;
#[allow(unused_imports)]
use crate::itlib::it_8027346c;
#[allow(unused_imports)]
use crate::itlib::it_80273484;
#[allow(unused_imports)]
use crate::itlib::it_8027349c;
#[allow(unused_imports)]
use crate::itlib::it_802734b4;
#[allow(unused_imports)]
use crate::itlib::it_80275228;
#[allow(unused_imports)]
use crate::itlib::it_80275240;
#[allow(unused_imports)]
use crate::itlib::COLLIDE_FLOOR_MASK;
#[allow(unused_imports)]
use crate::layout::it_2728_DatAttrs;
#[allow(unused_imports)]
use crate::layout::it_804D6D40_t;
#[allow(unused_imports)]
use crate::layout::itPokemonSpawn_DatAttrs;
#[allow(unused_imports)]
use crate::layout::Collide_LeftWallMask;
#[allow(unused_imports)]
use crate::layout::Collide_RightWallMask;
#[allow(unused_imports)]
use crate::layout::Fighter;
#[allow(unused_imports)]
use crate::layout::HitCapsule;
#[allow(unused_imports)]
use crate::layout::ItemCommonData;
#[allow(unused_imports)]
use crate::layout::ItemLink;
#[allow(unused_imports)]
use crate::layout::ItemPickTable;
#[allow(unused_imports)]
use crate::layout::ItemStateDesc;
#[allow(unused_imports)]
use crate::layout::PokemonSelectionState;
#[allow(unused_imports)]
use crate::layout::lb_80014638_arg1_t;
#[allow(unused_imports)]
use crate::layout::HSD_GOBJ_CLASS_ITEM;
#[allow(unused_imports)]
use crate::layout::It_Kind_L_Gun_Ray;
#[allow(unused_imports)]
use crate::layout::It_PKind_Marumine;
#[allow(unused_imports)]
use crate::layout::It_PKind_Start;
#[allow(unused_imports)]
use crate::layout::It_PKind_Terminate;
#[allow(unused_imports)]
use std::ptr::null_mut as null_mut_itlib3;
#[allow(unused_imports)]
use crate::helpers::pika_scale;
#[allow(unused_imports)]
use crate::itkinds11::it_80272cc0;
#[allow(unused_imports)]
use crate::itkinds13::swap_velocity;
#[allow(unused_imports)]
use crate::itkinds5::it_802ac5d8;
#[allow(unused_imports)]
use crate::itkinds5::it_802b3368;
#[allow(unused_imports)]
use crate::itkinds8::get_min_life;
#[allow(unused_imports)]
use crate::itkinds9::my_sqrtf_accurate;
#[allow(unused_imports)]
use crate::itlib::it_8026b3a8;
#[allow(unused_imports)]
use crate::itlib::it_80275444;
#[allow(unused_imports)]
use crate::itlib::it_80275594;
#[allow(unused_imports)]
use crate::itlib3::it_80272828;
#[allow(unused_imports)]
use crate::itlib3::it_80272860;
#[allow(unused_imports)]
use crate::layout::Article;
#[allow(unused_imports)]
use crate::layout::CommandInfo;
#[allow(unused_imports)]
use crate::layout::HSD_GObj;
#[allow(unused_imports)]
use crate::layout::HSD_JObj;
#[allow(unused_imports)]
use crate::layout::HSD_Joint;
#[allow(unused_imports)]
use crate::layout::Item;
#[allow(unused_imports)]
use crate::layout::ItemStateTable;
#[allow(unused_imports)]
use crate::layout::Vec as GcVec;
#[allow(unused_imports)]
use crate::layout::it_8026C47C_arg0_t;
#[allow(unused_imports)]
use crate::layout::itBombHeiAttributes;
#[allow(unused_imports)]
use crate::layout::itClimbersStringAttributes;
#[allow(unused_imports)]
use crate::layout::itLikelikeAttributes;
#[allow(unused_imports)]
use crate::layout::itNessPKFirepillarAttributes;
#[allow(unused_imports)]
use crate::layout::itSamusBombAttributes;
#[allow(unused_imports)]
use crate::layout::itSScopeAttributes;
#[allow(unused_imports)]
use crate::layout::ItemKind;
#[allow(unused_imports)]
use crate::layout::It_Kind_Capsule;
#[allow(unused_imports)]
use crate::layout::It_Kind_RabbitC;
#[allow(unused_imports)]
use melee_core::fp::fmadds;
#[allow(unused_imports)]
use melee_core::fp::fmsubs;
#[allow(unused_imports)]
use melee_core::vec::Vec3 as RVec;
#[allow(unused_imports)]
use melee_runtime::lbvector;
use core::ffi::c_void;
use core::ptr::null_mut;
use melee_types::*;

// BEGIN GENERATED EXT (rust/melee_world/gen/mtu/gen_tu.py; the callees of the C TU)
pub mod ext {
    #![allow(unreachable_code, non_upper_case_globals, non_snake_case, unused_imports, dead_code)]
    use super::*;
    use core::ffi::c_void;
    macro_rules! ext_fns {
        ($(fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $(=> $fb:expr)?;)*) => {
            pub mod hook {
                use super::*;
                $( pub static mut $name: Option<fn($($t),*) $(-> $r)?> = None; )*
            }
            $( pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { hook::$name } {
                    Some(f) => f($($a),*),
                    None => { $( return $fb; )? melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")) }
                }
            } )*
        };
    }
    ext_fns! {
    fn Command_Execute(a0: *mut CommandInfo, a1: u32) -> i32 => unsafe { melee_runtime::tu::lbcommand::Command_Execute(a0, a1) as _ };
    fn Item_8026AE84(a0: *mut Item, a1: i32, a2: u8, a3: u8) => unsafe { crate::tu::item::Item_8026AE84(a0, a1, a2, a3) };
    fn Item_8026AF0C(a0: *mut Item, a1: i32, a2: u8, a3: u8) => unsafe { crate::tu::item::Item_8026AF0C(a0, a1, a2, a3) };
    fn Item_8026AFA0(a0: *mut Item, a1: i32, a2: u8, a3: u8) => unsafe { crate::tu::item::Item_8026AFA0(a0, a1, a2, a3) };
    fn Item_8026B034(a0: *mut Item) => unsafe { crate::tu::item::Item_8026B034(a0) };
    fn Item_8026B074(a0: *mut Item) => unsafe { crate::tu::item::Item_8026B074(a0) };
    fn ScriptGame_HitRuleForget(a0: *mut HitCapsule);
    fn ScriptGame_HitRuleItemCreate(a0: *mut Item, a1: *mut HitCapsule);
    fn it_8026FCF8(a0: *mut Item, a1: *mut HitCapsule) => unsafe { crate::tu::itcoll::it_8026FCF8(a0, a1) };
    fn it_8027129C(a0: *mut HSD_GObj, a1: i32) => unsafe { crate::tu::itcoll::it_8027129C(a0, a1) };
    fn it_80272460(a0: *mut HitCapsule, a1: u32, a2: *mut HSD_GObj) => unsafe { crate::tu::itcoll::it_80272460(a0, a1, a2) };
    fn it_80272560(a0: *mut HSD_GObj, a1: i32) => unsafe { crate::tu::it_2725::it_80272560(a0, a1) };
    fn it_802725D4(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_802725D4(a0) };
    fn it_80273598(a0: *mut HSD_GObj, a1: i32, a2: i32) => unsafe { crate::tu::it_2725::it_80273598(a0, a1, a2) };
    fn it_80273600(a0: *mut HSD_GObj) => unsafe { crate::tu::it_2725::it_80273600(a0) };
    fn it_80273648(a0: *mut HSD_GObj, a1: i32, a2: i32) => unsafe { crate::tu::it_2725::it_80273648(a0, a1, a2) };
    fn it_80275594(a0: *mut HSD_GObj, a1: i32, a2: f32) => unsafe { crate::itlib::it_80275594(&mut *((*a0).user_data as *mut Item), a1, a2) };
    fn it_80278800(a0: *mut HSD_GObj, a1: i32, a2: i32, a3: *mut Vec, a4: *mut Vec, a5: i32, a6: f32) => unsafe { crate::tu::iteffect::it_80278800(a0, a1, a2, a3 as _, a4 as _, a5, a6) };
    fn lb_80014258(a0: *mut HSD_GObj, a1: *mut c_void, a2: Option<unsafe extern "C" fn(*mut HSD_GObj, *mut CommandInfo, i32)>) -> i32;
    fn lb_80014498(a0: *mut ColorOverlay);
    fn lb_800144C8(a0: *mut ColorOverlay, a1: *mut Fighter_804D653C_t, a2: i32, a3: i32) -> i32;
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
    pub use melee_runtime::tu::gobj_native::HSD_GObj_CurrentInvokedProc;
    pub use crate::tu::it_3F14::it_804D6D04;
}
// END GENERATED EXT

/// `F32_MAX`
pub const F32_MAX: f32 = 3.4028235e38;

/// `typedef struct itAnimlistCmdUnk` (u16 bitfields, GameCube order: x0_b0:6, opcode:8, x0_b14:2, x2:16).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct itAnimlistCmdUnk {
    pub bf_0: [u8; 2],
    pub x2: u16,
}

impl itAnimlistCmdUnk {
    /// `opcode:8`
    #[inline]
    pub fn opcode(&self) -> u32 {
        ((u16::from_be_bytes(self.bf_0) >> 2) & 0xFF) as u32
    }
}

/// Big-endian `((u16*) u)[k]`.
#[inline]
pub unsafe fn rd_u16(u: *const CmdUnion, k: usize) -> u16 {
    melee_core::ct!("rd_u16");
    let b = u as *const u8;
    u16::from_be_bytes([*b.add(2 * k), *b.add(2 * k + 1)])
}
/// Big-endian `((s16*) u)[k]`.
#[inline]
pub unsafe fn rd_s16(u: *const CmdUnion, k: usize) -> i16 {
    melee_core::ct!("rd_s16");
    rd_u16(u, k) as i16
}
/// Big-endian `*(u32*) u`.
#[inline]
pub unsafe fn rd_u32(u: *const CmdUnion) -> u32 {
    melee_core::ct!("rd_u32");
    let b = u as *const u8;
    u32::from_be_bytes([*b, *b.add(1), *b.add(2), *b.add(3)])
}
/// `((u8*) u)[k]`.
#[inline]
pub unsafe fn rd_u8(u: *const CmdUnion, k: usize) -> u8 {
    melee_core::ct!("rd_u8");
    *(u as *const u8).add(k)
}

#[inline]
unsafe fn item_of(g: *mut Item_GObj) -> *mut Item {
    (*g).user_data as *mut Item
}

#[inline]
unsafe fn next_cmd(cmd: *mut CommandInfo) {
    (*cmd).anon_8.u = (*cmd).anon_8.u.add(1);
}

/// `ItCmd it_803F22A8[16]`: the handler of opcode `10 + i`.
pub static it_803F22A8: [ItCmd; 16] = [
    Some(it_80278F2C),
    Some(it_802790C0),
    Some(it_80279544),
    Some(it_802795EC),
    Some(it_80279680),
    Some(it_802796C4),
    Some(it_8027978C),
    Some(it_802796FC),
    Some(it_80279720),
    Some(it_80279744),
    Some(it_80279768),
    Some(it_80279888),
    Some(it_802798D4),
    Some(it_8027990C),
    Some(it_80279958),
    Some(it_802799A8),
];

/// `static ItCmd it_804D51C8[2]` (4D51C8)
pub static it_804D51C8: [ItCmd; 2] = [Some(it_80279AF0), Some(it_80279B10)];

/// `void it_80278F2C(Item_GObj*, CommandInfo*)`: spawn an item effect from five command words.
#[inline(never)]
pub unsafe extern "C" fn it_80278F2C(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x40A09D31u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80278F2C");
    melee_core::referee_native!(it_80278F2C, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80278F2C(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let mut sp20 = Vec { x: 0.0, y: 0.0, z: 0.0 };
    let mut sp14 = Vec { x: 0.0, y: 0.0, z: 0.0 };
    let mut arg2: i32 = rd_u16((*cmd).anon_8.u, 0) as i32;
    arg2 &= 0x3FF;
    next_cmd(cmd);
    let arg6: i32 = melee_core::ppc::fctiwz_f32(rd_u16((*cmd).anon_8.u, 1) as f32);
    let ef_id = rd_u16((*cmd).anon_8.u, 0);
    next_cmd(cmd);
    sp20.x = 0.003906f32 * rd_s16((*cmd).anon_8.u, 0) as f32;
    sp20.y = 0.003906f32 * rd_s16((*cmd).anon_8.u, 1) as f32;
    next_cmd(cmd);
    sp20.z = 0.003906f32 * rd_s16((*cmd).anon_8.u, 0) as f32;
    sp14.x = 0.003906f32 * rd_s16((*cmd).anon_8.u, 1) as f32;
    next_cmd(cmd);
    sp14.y = 0.003906f32 * rd_s16((*cmd).anon_8.u, 0) as f32;
    sp14.z = 0.003906f32 * rd_s16((*cmd).anon_8.u, 1) as f32;
    next_cmd(cmd);
    ext::it_80278800(item_gobj, ef_id as i32, arg2, &mut sp20, &mut sp14, 0, arg6 as f32);
}

/// `void it_802790C0(Item_GObj*, CommandInfo*)`: (re)create hitbox `id` from six command words.
#[inline(never)]
pub unsafe extern "C" fn it_802790C0(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x2B5234B2u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802790C0");
    melee_core::referee_native!(it_802790C0, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_802790C0(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let u = (*cmd).anon_8.u;
    let hitbox_idx = (*u).it_create_hitbox_0.id();
    let x4 = (*u).it_create_hitbox_0.hit_group();
    let hb = &raw mut (*item).x5D4_hitboxes[hitbox_idx as usize];
    let hit = &raw mut (*hb).hit;

    if (*hit).state == HitCapsule_Disabled || (*hit).x4 != x4 {
        (*hit).x4 = x4;
        (*hit).state = HitCapsule_Enabled;
        (*item).xDC8_word.flags.set_x16(1);
        (*item).xDAA.xDAA_flag.x0.set_b2(0);
        ext::it_8026FCF8(item, hit);
    }

    let bone_idx = (*(*cmd).anon_8.u).it_create_hitbox_0.bone();
    if bone_idx != 0 {
        if (*item).xBBC_dynamicBoneTable.is_null() {
            panic!("itanimlist.c:0x8B: item can't set attack!");
        }
        (*hit).jobj = (*(*item).xBBC_dynamicBoneTable).bones[bone_idx as usize];
    } else {
        (*hit).jobj = (*item_gobj).hsd_obj as *mut HSD_JObj;
    }
    ext::ScriptGame_HitRuleForget(hit);
    let dmg = (*(*cmd).anon_8.u).it_create_hitbox_0.damage();
    ext::it_80272460(hit, melee_core::ppc::fcvt_u32(((*item).xC3C * (dmg as f32 * (*item).xC40))), item_gobj);
    next_cmd(cmd);

    (*hit).scale = 0.003906f32 * (*(*cmd).anon_8.u).create_hitbox_1.size() as f32;
    (*item).x3C = (*hit).scale;
    ext::it_80275594(item_gobj, hitbox_idx as i32, 1.0f32 / (*item).scl);
    (*hit).b_offset.x = 0.003906f32 * (*(*cmd).anon_8.u).create_hitbox_1.z_offset() as f32;
    next_cmd(cmd);
    (*hit).b_offset.y = 0.003906f32 * (*(*cmd).anon_8.u).create_hitbox_2.y_offset() as f32;
    (*hit).b_offset.z = 0.003906f32 * (*(*cmd).anon_8.u).create_hitbox_2.x_offset() as f32;
    next_cmd(cmd);

    (*hit).kb_angle = (*(*cmd).anon_8.u).create_hitbox_3.angle() as i32;
    (*hit).x24 = (*(*cmd).anon_8.u).create_hitbox_3.knockback_growth();
    (*hit).x28 = (*(*cmd).anon_8.u).create_hitbox_3.weight_set_knockback();
    (*hit).set_x43_b1(0);
    next_cmd(cmd);

    let w4 = &(*(*cmd).anon_8.u).it_create_hitbox_4;
    (*hit).x2C = w4.base_knockback();
    (*hit).element = w4.element();
    (*hit).set_x40_b0(w4.x40_b0() as _);
    (*hit).set_x40_b1(0);
    (*hit).x34 = w4.shield_damage();
    (*hit).sfx_severity = w4.sfx_severity() as i32;
    (*hit).sfx_kind = w4.sfx_kind() as _;
    (*hit).set_x40_b2(w4.x40_b2() as _);
    (*hit).set_x40_b3(w4.x40_b3() as _);
    next_cmd(cmd);

    let w5 = &(*(*cmd).anon_8.u).create_hitbox_5;
    (*hit).set_x40_b4(w5.x0() as _);
    (*hit).set_x41_b4(w5.x1_b0() as _);
    (*hit).set_x41_b5(w5.x1_b1() as _);
    (*hit).set_x41_b6(w5.x1_b2() as _);
    (*hit).set_x41_b7(w5.x1_b3() as _);
    (*hit).set_x42_b0(w5.x1_b4() as _);
    (*hit).set_x42_b1(w5.x1_b5() as _);
    (*hit).set_x42_b2(w5.x1_b6() as _);
    (*hit).set_x42_b3(w5.x1_b7() as _);
    let b2 = rd_u8((*cmd).anon_8.u, 2);
    (*hit).set_x42_b4((b2 >> 7) & 1);
    (*hit).set_x42_b5((b2 >> 6) & 1);
    (*hit).set_x42_b6((b2 >> 5) & 1);
    (*hit).set_x42_b7((b2 >> 4) & 1);
    (*hit).set_x43_b0((b2 >> 3) & 1);
    (*hb).set_x138((b2 >> 2) & 1);
    next_cmd(cmd);

    (*hit).set_x43_b2(0);
    ext::ScriptGame_HitRuleItemCreate(item, hit);
    if !ext::HSD_GObj_CurrentInvokedProc.is_null() && (*ext::HSD_GObj_CurrentInvokedProc).s_link > 11 {
        ext::it_8027129C(item_gobj, hitbox_idx as i32);
    }
}

/// `void it_80279544(Item_GObj*, CommandInfo*)`: set a hitbox's damage (13-bit raw value).
#[inline(never)]
pub unsafe extern "C" fn it_80279544(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x7D47834Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279544");
    melee_core::referee_native!(it_80279544, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279544(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let hit = &raw mut (*item).x5D4_hitboxes[(*(*cmd).anon_8.u).set_hitbox_damage.idx() as usize].hit;
    let val = (rd_u16((*cmd).anon_8.u, 1) & 0x1FFF) as u32;
    ext::it_80272460(hit, melee_core::ppc::fcvt_u32(((*item).xC3C * (val as f32 * (*item).xC40))), item_gobj);
    next_cmd(cmd);
}

/// `void it_802795EC(Item_GObj*, CommandInfo*)`: set a hitbox's size.
#[inline(never)]
pub unsafe extern "C" fn it_802795EC(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x6FD2EC1Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802795EC");
    melee_core::referee_native!(it_802795EC, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_802795EC(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let idx = (*(*cmd).anon_8.u).set_hitbox_scale.idx() as i32;
    let item = item_of(item_gobj);
    let hit = &raw mut (*item).x5D4_hitboxes[idx as usize].hit;
    (*hit).scale = 0.003906f32 * (*(*cmd).anon_8.u).set_hitbox_scale.value() as f32;
    (*item).x3C = (*hit).scale;
    ext::it_80275594(item_gobj, idx, 1.0f32 / (*item).scl);
    next_cmd(cmd);
}

/// `void it_80279680(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_80279680(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x92BA0077u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279680");
    melee_core::referee_native!(it_80279680, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279680(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_80272560(item_gobj, (*(*cmd).anon_8.u).set_throw_flags.hit_idx() as i32);
    next_cmd(cmd);
}

/// `void it_802796C4(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_802796C4(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x0BD876D8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802796C4");
    melee_core::referee_native!(it_802796C4, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_802796C4(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_802725D4(item_gobj);
    next_cmd(cmd);
}

/// `void it_802796FC(Item_GObj*, CommandInfo*)`: `xDAC_itcmd_var0 = hit_idx`.
#[inline(never)]
pub unsafe extern "C" fn it_802796FC(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x8AD0F000u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802796FC");
    melee_core::referee_native!(it_802796FC, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_802796FC(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    (*item_of(item_gobj)).xDAC_itcmd_var0 = (*(*cmd).anon_8.u).set_throw_flags.hit_idx();
    next_cmd(cmd);
}

/// `void it_80279720(Item_GObj*, CommandInfo*)`: the existing port in `itkinds14`, C ABI.
#[inline(never)]
pub unsafe extern "C" fn it_80279720(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x901452F6u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279720");
    melee_core::referee_native!(it_80279720, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279720(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    crate::itkinds14::it_80279720(&mut *item_of(item_gobj), &mut *cmd);
}

/// `void it_80279744(Item_GObj*, CommandInfo*)`: the existing port in `itkinds14`, C ABI.
#[inline(never)]
pub unsafe extern "C" fn it_80279744(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x9005486Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279744");
    melee_core::referee_native!(it_80279744, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279744(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    crate::itkinds14::it_80279744(&mut *item_of(item_gobj), &mut *cmd);
}

/// `void it_80279768(Item_GObj*, CommandInfo*)`: the existing port in `itkinds14`, C ABI.
#[inline(never)]
pub unsafe extern "C" fn it_80279768(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0xA009DECAu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279768");
    melee_core::referee_native!(it_80279768, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279768(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    crate::itkinds14::it_80279768(&mut *item_of(item_gobj), &mut *cmd);
}

/// `void it_8027978C(Item_GObj*, CommandInfo*)`: colour-overlay command (opcodes 0..2 set an
/// overlay from a following word, 10 / 11 clear one).
#[inline(never)]
pub unsafe extern "C" fn it_8027978C(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x87234F55u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027978C");
    melee_core::referee_native!(it_8027978C, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_8027978C(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let ptr = (*cmd).anon_8.u as *const itAnimlistCmdUnk;
    let opcode = (*ptr).opcode() as i32;
    (*cmd).anon_8.u = (*cmd).anon_8.u.add(1);
    match opcode {
        0 | 1 | 2 => {
            let arg1 = rd_u32((*cmd).anon_8.u);
            next_cmd(cmd);
            let arg2 = rd_u8((*cmd).anon_8.u, 2);
            let arg3 = rd_u8((*cmd).anon_8.u, 3);
            match opcode {
                0 => ext::Item_8026AE84(item, arg1 as i32, arg2, arg3),
                1 => ext::Item_8026AF0C(item, arg1 as i32, arg2, arg3),
                _ => ext::Item_8026AFA0(item, arg1 as i32, arg2, arg3),
            }
        }
        10 | 11 => {
            next_cmd(cmd);
            match opcode {
                10 => ext::Item_8026B034(item),
                _ => ext::Item_8026B074(item),
            }
        }
        _ => {}
    }
    next_cmd(cmd);
}

/// `void it_80279888(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_80279888(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0xC58F6591u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279888");
    melee_core::referee_native!(it_80279888, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279888(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let w = &(*(*cmd).anon_8.u).unk33;
    ext::it_80273598(item_gobj, w.unk0() as i32, w.unk1() as i32);
    next_cmd(cmd);
}

/// `void it_802798D4(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_802798D4(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0xC22435A9u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802798D4");
    melee_core::referee_native!(it_802798D4, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_802798D4(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    ext::it_80273600(item_gobj);
    next_cmd(cmd);
}

/// `void it_8027990C(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_8027990C(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0xDE0C74D3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_8027990C");
    melee_core::referee_native!(it_8027990C, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_8027990C(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let w = &(*(*cmd).anon_8.u).unk33;
    ext::it_80273648(item_gobj, w.unk0() as i32, w.unk1() as i32);
    next_cmd(cmd);
}

/// `void it_80279958(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_80279958(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x5504E163u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279958");
    melee_core::referee_native!(it_80279958, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279958(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let it = item_of(item_gobj);
    let w = &(*(*cmd).anon_8.u).unk13;
    it_80279B88(it, w.unk1() as i32, w.unk2() as i32);
    next_cmd(cmd);
}

/// `void it_802799A8(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_802799A8(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x5D368AC7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802799A8");
    melee_core::referee_native!(it_802799A8, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_802799A8(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    it_80279BBC(item_of(item_gobj));
    next_cmd(cmd);
}

/// `void it_802799E4(Item_GObj*)`: runs the item's script: every command whose timer has run out.
#[inline(never)]
pub unsafe extern "C" fn it_802799E4(item_gobj: *mut Item_GObj) {
    core::hint::black_box(0x612C03B7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_802799E4");
    melee_core::referee_native!(it_802799E4, [R(item_gobj, "HSD_GObj")], v, it_802799E4(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    let cmd = &raw mut (*item).x524_cmd;

    (*cmd).frame_count = (*item).x5CC_currentAnimFrame;
    (*item).xDBC.xDBC_itcmd_var4_word = 0;

    if (*cmd).anon_8.u.is_null() {
        return;
    }

    if (*cmd).timer != F32_MAX {
        (*cmd).timer -= (*item).x5D0_animFrameSpeed;
    }

    loop {
        if (*cmd).anon_8.u.is_null() {
            return;
        }
        if (*cmd).timer == F32_MAX {
            if (*cmd).frame_count >= (*item).x5D0_animFrameSpeed {
                return;
            }
            (*cmd).timer = -(*cmd).frame_count;
        } else if (*cmd).timer > 0.0 {
            return;
        }

        let mut opcode = (*(*cmd).anon_8.u).unk0.opcode();
        if ext::Command_Execute(cmd, opcode) == 0 {
            opcode = opcode.wrapping_sub(10);
            (it_803F22A8[opcode as usize].unwrap())(item_gobj, cmd);
        }
    }
}

/// `void it_80279AF0(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_80279AF0(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0xAD9BC698u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279AF0");
    melee_core::referee_native!(it_80279AF0, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279AF0(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    it_80278F2C(item_gobj, cmd);
}

/// `void it_80279B10(Item_GObj*, CommandInfo*)`
#[inline(never)]
pub unsafe extern "C" fn it_80279B10(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo) {
    core::hint::black_box(0x4C4AE86Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279B10");
    melee_core::referee_native!(it_80279B10, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo")], v, it_80279B10(item_gobj, cmd)); // referee: entry hook (gen_entry_hooks.py)
    it_8027978C(item_gobj, cmd);
}

/// `void fn_80279B30(Item_GObj*, CommandInfo*, int arg2)`: colour-overlay callback (opcodes 21, 22).
#[inline(never)]
pub unsafe extern "C" fn fn_80279B30(item_gobj: *mut Item_GObj, cmd: *mut CommandInfo, arg2: i32) {
    core::hint::black_box(0x39B33C7Fu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("fn_80279B30");
    melee_core::referee_native!(fn_80279B30, [R(item_gobj, "HSD_GObj"), R(cmd, "CommandInfo"), I(arg2)], v, fn_80279B30(item_gobj, cmd, arg2)); // referee: entry hook (gen_entry_hooks.py)
    let idx = arg2.wrapping_sub(21);
    (it_804D51C8[idx as usize].unwrap())(item_gobj, cmd);
}

/// `void it_80279B64(Item*)`
#[inline(never)]
pub unsafe extern "C" fn it_80279B64(item: *mut Item) {
    core::hint::black_box(0xBA525159u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279B64");
    melee_core::referee_native!(it_80279B64, [R(item, "Item")], v, it_80279B64(item)); // referee: entry hook (gen_entry_hooks.py)
    ext::lb_80014498(&raw mut (*item).x548_colorOverlay);
}

/// `void it_80279B88(Item*, s32, s32)`
#[inline(never)]
pub unsafe extern "C" fn it_80279B88(item: *mut Item, arg1: i32, arg2: i32) {
    core::hint::black_box(0x3A3982F3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279B88");
    melee_core::referee_native!(it_80279B88, [R(item, "Item"), I(arg1), I(arg2)], v, it_80279B88(item, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    ext::lb_800144C8(&raw mut (*item).x548_colorOverlay, ext::it_804D6D04, arg1, arg2);
}

/// `void it_80279BBC(Item*)`
#[inline(never)]
pub unsafe extern "C" fn it_80279BBC(item: *mut Item) {
    core::hint::black_box(0x73BFA888u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279BBC");
    melee_core::referee_native!(it_80279BBC, [R(item, "Item")], v, it_80279BBC(item)); // referee: entry hook (gen_entry_hooks.py)
    ext::lb_80014498(&raw mut (*item).x548_colorOverlay);
}

/// `void it_80279BE0(Item_GObj*)`: runs the colour-overlay script until it stops yielding.
#[inline(never)]
pub unsafe extern "C" fn it_80279BE0(item_gobj: *mut Item_GObj) {
    core::hint::black_box(0xC4CB60FEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("it_80279BE0");
    melee_core::referee_native!(it_80279BE0, [R(item_gobj, "HSD_GObj")], v, it_80279BE0(item_gobj)); // referee: entry hook (gen_entry_hooks.py)
    let item = item_of(item_gobj);
    while ext::lb_80014258(item_gobj, &raw mut (*item).x548_colorOverlay as *mut c_void, Some(fn_80279B30)) != 0 {
        ext::lb_80014498(&raw mut (*item).x548_colorOverlay);
    }
}

// ---- folded from itkinds14.rs (consolidation steps 21/22) ----
// ---- itanimlist.c -----------------------------------------------------------------------

/// `it_80279768_fp`: `xDBC_itcmd_var4.flags.x0 = true`, next command.
/// # Safety
/// `cmd.u` points into a command array (one past is formed, as in C).
pub unsafe fn it_80279768_fp(ip: &mut Item, cmd: &mut CommandInfo) {
    melee_core::ct!("it_80279768_fp");
    ip.xDBC.xDBC_itcmd_var4.flags.set_x0(1);
    cmd.anon_8.u = cmd.anon_8.u.add(1);
}

/// `it_80279720_fp`: `xDB0_itcmd_var1 = cmd->u->set_throw_flags.hit_idx`, next command.
/// # Safety
/// As `it_80279768_fp`; `cmd.u` valid to read.
pub unsafe fn it_80279720_fp(ip: &mut Item, cmd: &mut CommandInfo) {
    melee_core::ct!("it_80279720_fp");
    ip.xDB0_itcmd_var1 = (*cmd.anon_8.u).set_throw_flags.hit_idx();
    cmd.anon_8.u = cmd.anon_8.u.add(1);
}

/// `it_80279744_fp`: `xDB4_itcmd_var2 = cmd->u->set_throw_flags.hit_idx`, next command.
/// # Safety
/// As `it_80279720_fp`.
pub unsafe fn it_80279744_fp(ip: &mut Item, cmd: &mut CommandInfo) {
    melee_core::ct!("it_80279744_fp");
    ip.xDB4_itcmd_var2 = (*cmd.anon_8.u).set_throw_flags.hit_idx();
    cmd.anon_8.u = cmd.anon_8.u.add(1);
}

// ---- folded from itlib3.rs (consolidation steps 21/22) ----
// ---- itanimlist.c ----------------------------------------------------------------------

/// `it_802795EC`: item script "set hitbox scale".
/// # Safety
/// `cmd.anon_8.u` must point to a valid command followed by the next one.
pub unsafe fn it_802795ec(ip: &mut Item, cmd: &mut CommandInfo) {
    melee_core::ct!("it_802795ec");
    melee_core::referee_native!(it_802795EC, [R(ip as *const _ as *mut u8, "Item"), R(cmd as *const _ as *mut u8, "CommandInfo")], v, it_802795ec(ip, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let c = &(*cmd.anon_8.u).set_hitbox_scale;
    let idx = c.idx() as i32;
    let value = c.value();
    let hit = &mut ip.x5D4_hitboxes[idx as usize].hit;
    hit.scale = 0.003906f32 * value as f32;
    ip.x3C = hit.scale;
    let m = 1.0f32 / ip.scl;
    it_80275594(ip, idx, m);
    cmd.anon_8.u = cmd.anon_8.u.add(1);
}

/// `it_802796FC`: item script "set throw flags" (`xDAC_itcmd_var0 = hit_idx`).
/// # Safety
/// As [`it_802795ec`].
pub unsafe fn it_802796fc(ip: &mut Item, cmd: &mut CommandInfo) {
    melee_core::ct!("it_802796fc");
    melee_core::referee_native!(it_802796FC, [R(ip as *const _ as *mut u8, "Item"), R(cmd as *const _ as *mut u8, "CommandInfo")], v, it_802796fc(ip, cmd)); // referee: entry hook (gen_entry_hooks.py)
    ip.xDAC_itcmd_var0 = (*cmd.anon_8.u).set_throw_flags.hit_idx();
    cmd.anon_8.u = cmd.anon_8.u.add(1);
}
