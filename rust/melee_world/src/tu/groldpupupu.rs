//! Port of src/melee/gr/groldpupupu.c (Dream Land 1.0 "old": the Whispy wind cycle, the clouds and the
//! enemy spawner). Every function of the TU, native: pointers into the game's structs, callees of
//! other TUs through `ext` hooks. Checked against the C (whole TU, shipping contraction, stateful
//! oracle) by tests/tu_groldpupupu.rs; regenerate the C side with
//! `python rust/melee_world/gen/cref/run_gr.py groldpupupu`.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs, unused_variables, dead_code)]

#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#![allow(unused_variables, unused_parens, unused_comparisons, unused_unsafe, unused_mut)]
#[allow(unused_imports)]
use crate::gr::trivial::*;
#[allow(unused_imports)]
use crate::vec::Vec3 as Vec3_leaves;
#[allow(unused_imports)]
use crate::gr::leaves::{in_box};
#[allow(unused_imports)]
use crate::gr::forward::*;
use core::ffi::c_void;
use core::ptr::null_mut;
use melee_core::fp::fmadds;
use melee_runtime::cabi::f2i32;
use melee_types::inline::*;
use melee_types::*;

// BEGIN GENERATED EXT (rust/melee_world/gen/cref/gen_tu.py; the callees of the C TU)
pub mod ext {
    #![allow(non_upper_case_globals, non_snake_case, unused_imports, dead_code)]
    use super::*;
    use core::ffi::c_void;
    macro_rules! ext_none {
        ($name:ident, ($($a:ident),*)) => { melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")) };
        ($name:ident, ($($a:ident),*), $def:expr) => { ($def)($($a),*) };
    }
    macro_rules! ext_fns {
        ($(fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $(= $def:expr)?;)*) => {
            pub mod hook {
                use super::*;
                $( pub static mut $name: Option<fn($($t),*) $(-> $r)?> = None; )*
            }
            $( pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { hook::$name } {
                    Some(f) => f($($a),*),
                    None => ext_none!($name, ($($a),*) $(, $def)?),
                }
            } )*
        };
    }
    ext_fns! {
    fn Camera_LogicBounds(a0: *mut f32, a1: *mut f32, a2: *mut f32) -> i32;
    fn Camera_RequestQuake(a0: u32, a1: *mut Vec) = |a0: u32, a1: *mut Vec| unsafe { crate::tu::camera::Camera_RequestQuake(a0 as _, a1 as _) };
    fn GObj_SetupGXLink(a0: *mut HSD_GObj, a1: Option<unsafe extern "C" fn(*mut HSD_GObj, isize)>, a2: u8, a3: u32) = |a0: *mut HSD_GObj, a1: Option<unsafe extern "C" fn(*mut HSD_GObj, isize)>, a2: u8, a3: u32| { unsafe { melee_runtime::tu::gobj_native::GObj_SetupGXLink(a0 as _, a1 as _, a2 as _, a3 as _); } };
    fn Ground_801C0498() -> f32 = || unsafe { crate::tu::ground::Ground_801C0498() as _ };
    fn Ground_801C39C0() = || { unsafe { crate::tu::ground::Ground_801C39C0(); } };
    fn Ground_801C3BB4() = || { unsafe { crate::tu::ground::Ground_801C3BB4(); } };
    fn Ground_801C3FA4(a0: *mut HSD_GObj, a1: i32) -> *mut HSD_JObj = |a0: *mut HSD_GObj, a1: i32| unsafe { crate::tu::ground::Ground_801C3FA4(a0 as _, a1 as _) as _ };
    fn Ground_801C4A08(a0: *mut HSD_GObj) = |a0: *mut HSD_GObj| { unsafe { crate::tu::ground::Ground_801C4A08(a0 as _); } };
    fn Ground_GetMapGObj(a0: i32) -> *mut HSD_GObj = |a0: i32| unsafe { crate::tu::ground::Ground_GetMapGObj(a0 as _) as _ };
    fn Ground_GetStageGObj(a0: i32) -> *mut HSD_GObj = |a0: i32| unsafe { crate::tu::ground::Ground_GetStageGObj(a0 as _) as _ };
    fn Ground_GetYakumonoParam() -> *mut c_void = || unsafe { crate::tu::ground::Ground_GetYakumonoParam() as _ };
    fn Ground_InitMapColl(a0: *mut HSD_JObj, a1: i32) -> i32 = |a0: *mut HSD_JObj, a1: i32| unsafe { crate::tu::ground::Ground_InitMapColl(a0 as _, a1 as _) as _ };
    fn HSD_GObj_SetupProc(a0: *mut HSD_GObj, a1: Option<unsafe extern "C" fn(*mut HSD_GObj)>, a2: u8) -> *mut HSD_GObjProc = |a0: *mut HSD_GObj, a1: Option<unsafe extern "C" fn(*mut HSD_GObj)>, a2: u8| unsafe { melee_runtime::tu::gobj_native::HSD_GObj_SetupProc(a0 as _, a1 as _, a2 as _) as _ };
    fn HSD_JObjClearFlagsAll(a0: *mut HSD_JObj, a1: u32) = |a0: *mut HSD_JObj, a1: u32| { unsafe { melee_runtime::tu::jobj_world::HSD_JObjClearFlagsAll(a0 as _, a1 as _); } };
    fn HSD_JObjSetFlagsAll(a0: *mut HSD_JObj, a1: u32) = |a0: *mut HSD_JObj, a1: u32| { unsafe { melee_runtime::tu::jobj_world::HSD_JObjSetFlagsAll(a0 as _, a1 as _); } };
    fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) = |a0: *mut HSD_JObj| { unsafe { melee_runtime::tu::jobj_world::HSD_JObjSetMtxDirtySub(a0 as _); } };
    fn HSD_Randf() -> f32 = || melee_runtime::tu::random::HSD_Randf(melee_runtime::tu::globals::rand());
    fn HSD_Randi(a0: i32) -> i32 = |a0: i32| melee_runtime::tu::random::HSD_Randi(melee_runtime::tu::globals::rand(), a0);
    fn ftCo_800C06E8(a0: *mut HSD_GObj, a1: i32, a2: *mut c_void) = |a0: *mut HSD_GObj, a1: i32, a2: *mut c_void| { unsafe { crate::ftdevice::ftCo_800C06E8(a0 as _, a1 as _, core::mem::transmute(a2)); } };
    fn ftLib_GetOpponentsDir(a0: *mut Vec, a1: *mut HSD_GObj) -> f32;
    fn ftLib_GetPos(a0: *mut HSD_GObj, a1: *mut Vec) = |a0: *mut HSD_GObj, a1: *mut Vec| { unsafe { let _ = crate::ftlib::ftLib_GetPos(a0 as _, a1 as _); } };
    fn grAnime_801C7FF8(a0: *mut HSD_GObj, a1: i32, a2: i32, a3: i32, a4: f32, a5: f32) = |a0: *mut HSD_GObj, a1: i32, a2: i32, a3: i32, a4: f32, a5: f32| { unsafe { crate::tu::granime::grAnime_801C7FF8(a0 as _, a1 as _, a2 as _, a3 as _, a4 as _, a5 as _); } };
    fn grAnime_801C8138(a0: *mut HSD_GObj, a1: i32, a2: i32) = |a0: *mut HSD_GObj, a1: i32, a2: i32| { unsafe { crate::tu::granime::grAnime_801C8138(a0 as _, a1 as _, a2 as _); } };
    fn grAnime_801C83D0(a0: *mut HSD_GObj, a1: i32, a2: i32) -> i32 = |a0: *mut HSD_GObj, a1: i32, a2: i32| unsafe { crate::tu::granime::grAnime_801C83D0(a0 as _, a1 as _, a2 as _) as _ };
    fn grDisplay_801C5DB0(a0: *mut HSD_GObj, a1: isize) = |a0: *mut HSD_GObj, a1: isize| { unsafe { crate::tu::grdisplay::grDisplay_801C5DB0(a0 as _, a1 as _); } };
    fn grMaterial_801C8858(a0: *mut HSD_JObj, a1: u32) = |a0: *mut HSD_JObj, a1: u32| { unsafe { crate::tu::grmaterial::grMaterial_801C8858(a0 as _, a1 as _); } };
    fn grZakoGenerator_801CAE04(a0: *mut grZakoGenerator_SpawnDesc) -> *mut HSD_GObj = |a0: *mut grZakoGenerator_SpawnDesc| unsafe { crate::tu::grzakogenerator::grZakoGenerator_801CAE04(a0 as _) as _ };
    fn lbAudioAx_800237A8(a0: i32, a1: i32, a2: i32) -> i32 = |a0: i32, a1: i32, a2: i32| unsafe { melee_runtime::tu::lbaudio_ax::lbAudioAx_800237A8(a0 as _, a1 as _, a2 as _) as _ };
    fn lb_8000B1CC(a0: *mut HSD_JObj, a1: *mut Vec, a2: *mut Vec) = |a0: *mut HSD_JObj, a1: *mut Vec, a2: *mut Vec| { unsafe { melee_runtime::tu::lb_00B0::lb_8000B1CC(a0 as _, a1 as _, a2 as _); } };
    fn lb_800115F4() = || { unsafe { melee_runtime::tu::lb_00F9::lb_800115F4(); } };
    fn lb_80011A50(a0: *mut Vec, a1: i32, a2: f32, a3: f32, a4: f32, a5: f32, a6: f32, a7: f32, a8: f32) -> *mut lb_80011A50_t = |a0: *mut Vec, a1: i32, a2: f32, a3: f32, a4: f32, a5: f32, a6: f32, a7: f32, a8: f32| unsafe { melee_runtime::tu::lb_00F9::lb_80011A50(a0 as _, a1 as _, a2 as _, a3 as _, a4 as _, a5 as _, a6 as _, a7 as _, a8 as _) as _ };
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
        #[inline(never)]
        pub unsafe extern "C" fn HSD_JObjSetMtxDirtySub(a0: *mut HSD_JObj) { core::hint::black_box(0xE5542536u32); /* fn identity */ super::HSD_JObjSetMtxDirtySub(a0) }
        #[inline(never)]
        pub unsafe extern "C" fn grDisplay_801C5DB0(a0: *mut HSD_GObj, a1: isize) { core::hint::black_box(0x8476791Du32); /* fn identity */ super::grDisplay_801C5DB0(a0, a1) }
    }
    // Data defined in other TUs (the tests set them).
    pub use crate::tu::ground::stage_info;
}
// END GENERATED EXT

struct Dirty;
impl JObjDirty for Dirty {
    fn set_mtx_dirty(&mut self, _j: &mut HSD_JObj) { unreachable!("HSD_JObjSetMtxDirty (out of line) is not called by this TU") }
    fn set_mtx_dirty_sub(&mut self, j: &mut HSD_JObj) { ext::HSD_JObjSetMtxDirtySub(j) }
}

/// gr/inlines.h `Ground_StartMapAnim`.
unsafe fn Ground_StartMapAnim(gobj: *mut HSD_GObj) {
    let gp = (*gobj).user_data as *mut Ground;
    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, 0);
}

/// gr/inlines.h `Ground_InitMapCollAndAnim`.
unsafe fn Ground_InitMapCollAndAnim(gobj: *mut HSD_GObj) {
    let gp = (*gobj).user_data as *mut Ground;
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    ext::Ground_InitMapColl(jobj, (*gp).map_id as i32);
    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, 0);
}

/// `struct grOldpupupu_YakumonoParam` (file-local in the C).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct grOldpupupu_YakumonoParam {
    pub x0: i16,
    pub x2: i16,
    pub x4: i16,
    pub x6: i16,
    pub x8: i32,
    pub xC: i32,
    pub x10: f32,
    pub x14: f32,
    pub x18: f32,
    pub x1C: f32,
    pub x20: f32,
    pub x24: f32,
    pub x28: f32,
    pub x2C: f32,
    pub x30: f32,
}
melee_core::gc_layout!(grOldpupupu_YakumonoParam, "grOldpupupu_YakumonoParam", size 0x34, align 4, [
    x0 @ 0x0: 2 "s16", x2 @ 0x2: 2 "s16", x4 @ 0x4: 2 "s16", x6 @ 0x6: 2 "s16",
    x8 @ 0x8: 4 "int", xC @ 0xC: 4 "int", x10 @ 0x10: 4 "f32", x14 @ 0x14: 4 "f32", x18 @ 0x18: 4 "f32",
    x1C @ 0x1C: 4 "f32", x20 @ 0x20: 4 "f32", x24 @ 0x24: 4 "f32", x28 @ 0x28: 4 "f32", x2C @ 0x2C: 4 "f32",
    x30 @ 0x30: 4 "f32",
]);

/// `typedef struct grOldPupupuSpawnDesc`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct grOldPupupuSpawnDesc {
    pub x0: i8,
    pub x1: i8,
    pub x2: i16,
}
melee_core::gc_layout!(grOldPupupuSpawnDesc, "grOldPupupuSpawnDesc", size 4, align 2, [
    x0 @ 0x0: 1 "s8", x1 @ 0x1: 1 "s8", x2 @ 0x2: 2 "s16",
]);

/// `static struct grOldpupupu_YakumonoParam* yakumono_param`
pub static mut yakumono_param: *mut grOldpupupu_YakumonoParam = null_mut();

/// `static void* grOp_804D6A9C`
pub static mut grOp_804D6A9C: *mut c_void = null_mut();

pub static mut grOp_804D48A0: [[i32; 2]; 1] = [[4, 0]];
pub static mut grOp_804D48A8: [[i32; 2]; 1] = [[5, 1]];
pub static mut grOp_804D48B0: [[i32; 2]; 1] = [[2, 3]];
pub static mut grOp_804D48C8: [[i32; 2]; 1] = [[4, 0]];
pub static mut grOp_804D48D0: [[i32; 2]; 1] = [[5, 1]];
pub static mut grOp_804D48D8: [[i32; 2]; 1] = [[2, 3]];
pub static mut grOp_804D48E0: [[i32; 2]; 1] = [[1, 0]];

/// `grOp_803E67B0` (3E67B0)
pub static mut grOp_803E67B0: [grOldPupupuSpawnDesc; 10] = [
    grOldPupupuSpawnDesc { x0: -1, x1: 1, x2: 1 },
    grOldPupupuSpawnDesc { x0: 1, x1: 1, x2: 3 },
    grOldPupupuSpawnDesc { x0: 1, x1: 1, x2: 5 },
    grOldPupupuSpawnDesc { x0: -1, x1: 1, x2: 7 },
    grOldPupupuSpawnDesc { x0: -1, x1: 0, x2: 9 },
    grOldPupupuSpawnDesc { x0: 1, x1: 0, x2: 11 },
    grOldPupupuSpawnDesc { x0: -1, x1: 0, x2: 13 },
    grOldPupupuSpawnDesc { x0: 1, x1: 0, x2: 15 },
    grOldPupupuSpawnDesc { x0: -1, x1: 0, x2: 17 },
    grOldPupupuSpawnDesc { x0: 1, x1: 0, x2: 19 },
];

/// `grOp_803E67D8` (3E67D8)
pub static mut grOp_803E67D8: [i32; 3] = [0, 1, 2];

/// `grOp_803E67E4` (3E67E4)
pub static mut grOp_803E67E4: [Vec3; 2] = [Vec3 { x: -1.0, y: 0.0, z: 0.0 }, Vec3 { x: 1.0, y: 0.0, z: 0.0 }];

const fn cb(on_init: HSD_GObjEvent, callback1: HSD_GObjPredicate, gobj_proc: HSD_GObjEvent, callback3: Option<unsafe extern "C" fn(*mut Ground_GObj)>, flags: u32) -> StageCallbacks {
    StageCallbacks { on_init, callback1, gobj_proc, callback3, x10: StageCallbacks_x10 { flags: u32::to_be(flags) } }
}

/// `grOp_StageCallbacks` (3E66A8)
pub static mut grOp_StageCallbacks: [StageCallbacks; 9] = [
    cb(Some(stageGObj0_OnInit), Some(grOldPupupu_802109C8), Some(grOldPupupu_802109D0), Some(grOldPupupu_802109D4), 0),
    cb(Some(grOldPupupu_802109D8), Some(grOldPupupu_80210A1C), Some(grOldPupupu_80210A24), Some(grOldPupupu_80210B00), 0),
    cb(Some(grOldPupupu_80210BE4), Some(grOldPupupu_80210C2C), Some(grOldPupupu_80210C34), Some(grOldPupupu_80210C78), 0),
    cb(Some(grOldPupupu_80211110), Some(grOldPupupu_8021118C), Some(grOldPupupu_80211194), Some(grOldPupupu_80211198), 0),
    cb(Some(grOldPupupu_80210B04), Some(grOldPupupu_80210B48), Some(grOldPupupu_80210B50), Some(grOldPupupu_80210B54), 0),
    cb(Some(grOldPupupu_80210B58), Some(grOldPupupu_80210BB8), Some(grOldPupupu_80210BC0), Some(grOldPupupu_80210BE0), (1 << 30) | (1 << 31)),
    cb(Some(grOldPupupu_80211C10), Some(grOldPupupu_80211C14), Some(grOldPupupu_80211C1C), Some(grOldPupupu_80211C9C), 0),
    cb(Some(grOldPupupu_8021119C), Some(grOldPupupu_80211284), Some(grOldPupupu_802113E0), Some(grOldPupupu_80211C0C), 0),
    cb(Some(grOldPupupu_80210C7C), Some(grOldPupupu_80210D08), Some(grOldPupupu_80210D10), Some(grOldPupupu_8021110C), 0),
];

/// `grOp_StageData` (3E6748)
pub static mut grOp_StageData: StageData = StageData {
    grkind: Gr_Kind_OldPupupu as _,
    callbacks: unsafe { &raw mut grOp_StageCallbacks as *mut StageCallbacks },
    data1: b"/GrOp.dat\0".as_ptr() as *mut i8,
    on_init: Some(grOldPupupu_802107E0),
    on_demo_init: Some(grOldPupupu_802107DC),
    on_load: Some(grOldPupupu_80210884),
    on_start: Some(grOldPupupu_80210888),
    callback4: Some(grOldPupupu_802108AC),
    on_touch_line: Some(grOldPupupu_80211CA0),
    on_check_shadow_render: Some(grOldPupupu_80211CA8),
    flags2: 1 << 0,
    joints: null_mut(),
    joint_count: 0,
};

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802107DC(_arg: i32) { core::hint::black_box(0xB0F5474Bu32); /* fn identity */ melee_core::ct!("grOldPupupu_802107DC");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802107E0() {
    core::hint::black_box(0x67F712F7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_802107E0");
    melee_core::referee_native!(grOldPupupu_802107E0, [], v, grOldPupupu_802107E0()); // referee: entry hook (gen_entry_hooks.py)
    yakumono_param = ext::Ground_GetYakumonoParam() as *mut grOldpupupu_YakumonoParam;
    ext::stage_info.unk8C.set_b4(0);
    ext::stage_info.unk8C.set_b5(1);
    grOldPupupu_802108B4(0);
    grOldPupupu_802108B4(3);
    grOldPupupu_802108B4(7);
    grOldPupupu_802108B4(5);
    grOldPupupu_802108B4(4);
    grOldPupupu_802108B4(6);
    grOldPupupu_802108B4(1);
    grOldPupupu_802108B4(8);
    ext::Ground_801C39C0();
    ext::Ground_801C3BB4();
    grOp_804D6A9C = null_mut();
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210884() { core::hint::black_box(0x4B32447Fu32); /* fn identity */ melee_core::ct!("grOldPupupu_80210884");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210888() {
    core::hint::black_box(0x4F324ACBu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210888");
    melee_core::referee_native!(grOldPupupu_80210888, [], v, grOldPupupu_80210888()); // referee: entry hook (gen_entry_hooks.py)
    ext::grZakoGenerator_801CAE04(null_mut());
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802108AC() -> i32 {
    core::hint::black_box(0x4130FEEFu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_802108AC");
    melee_core::referee_native!(grOldPupupu_802108AC, [], i, grOldPupupu_802108AC()); // referee: entry hook (gen_entry_hooks.py)
    0
}

/// Spells out `Ground_SetupStageCallbacks` (no `Mex_GrBind`) so that it stays out-of-line.
#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802108B4(arg0: i32) -> *mut HSD_GObj {
    core::hint::black_box(0x502ED7F5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_802108B4");
    melee_core::referee_native!(grOldPupupu_802108B4, [I(arg0)], p, grOldPupupu_802108B4(arg0)); // referee: entry hook (gen_entry_hooks.py)
    let callbacks = (&raw mut grOp_StageCallbacks as *mut StageCallbacks).add(arg0 as usize);
    let gobj = ext::Ground_GetStageGObj(arg0);
    if !gobj.is_null() {
        let gp = (*gobj).user_data as *mut Ground;
        (*gp).x8_callback = None;
        (*gp).xC_callback = None;
        ext::GObj_SetupGXLink(gobj, Some(ext::cb::grDisplay_801C5DB0), 3, 0);
        if (*callbacks).callback3.is_some() {
            (*gp).x1C_callback = (*callbacks).callback3;
        }
        if let Some(f) = (*callbacks).on_init {
            melee_core::referee_call_dyn!(f as usize, [R(gobj, "HSD_GObj")], v, f(gobj));
        }
        if (*callbacks).gobj_proc.is_some() {
            ext::HSD_GObj_SetupProc(gobj, (*callbacks).gobj_proc, 4);
        }
    }
    gobj
}

#[inline(never)]
pub unsafe extern "C" fn stageGObj0_OnInit(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x0E0FB286u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("stageGObj0_OnInit");
    melee_core::referee_native!(stageGObj0_OnInit, [R(gobj, "HSD_GObj")], v, stageGObj0_OnInit(gobj)); // referee: entry hook (gen_entry_hooks.py)
    Ground_StartMapAnim(gobj);
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802109C8(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xE354A833u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_802109C8");
    melee_core::referee_native!(grOldPupupu_802109C8, [R(_gobj, "HSD_GObj")], i, grOldPupupu_802109C8(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802109D0(_arg: *mut HSD_GObj) { core::hint::black_box(0xF156FCD4u32); /* fn identity */ melee_core::ct!("grOldPupupu_802109D0");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802109D4(_arg: *mut HSD_GObj) { core::hint::black_box(0xED56F688u32); /* fn identity */ melee_core::ct!("grOldPupupu_802109D4");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802109D8(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xE956F03Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_802109D8");
    melee_core::referee_native!(grOldPupupu_802109D8, [R(gobj, "HSD_GObj")], v, grOldPupupu_802109D8(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    (*gp).u.oldpupupu.xC4 = 0;
    (*gp).u.oldpupupu.xC8 = 0;
    (*gp).u.oldpupupu.xCC = 0;
    (*gp).u.oldpupupu.xD0 = 1;
    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, 0);
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210A1C(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x3B4529A8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210A1C");
    melee_core::referee_native!(grOldPupupu_80210A1C, [R(_gobj, "HSD_GObj")], i, grOldPupupu_80210A1C(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210A24(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xD04852CEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210A24");
    melee_core::referee_native!(grOldPupupu_80210A24, [R(gobj, "HSD_GObj")], v, grOldPupupu_80210A24(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    let v = &mut (*gp).u.oldpupupu;
    if (grOp_804D6A9C as usize as i32) == 0 && v.xD0 == 1 {
        v.xD0 = 0;
        match v.xC8 {
            0 => ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48A0[v.xCC as usize][v.xD4 as usize]),
            1 => ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48B0[v.xCC as usize][v.xD4 as usize]),
            2 => ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48A8[v.xCC as usize][v.xD4 as usize]),
            _ => {}
        }
    }
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210B00(_arg: *mut HSD_GObj) { core::hint::black_box(0x04F71969u32); /* fn identity */ melee_core::ct!("grOldPupupu_80210B00");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210B04(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x08F71FB5u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210B04");
    melee_core::referee_native!(grOldPupupu_80210B04, [R(gobj, "HSD_GObj")], v, grOldPupupu_80210B04(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, 0);
    (*gp).x10_flags.set_b5(1);
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210B48(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x9500F675u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210B48");
    melee_core::referee_native!(grOldPupupu_80210B48, [R(_gobj, "HSD_GObj")], i, grOldPupupu_80210B48(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210B50(_arg: *mut HSD_GObj) { core::hint::black_box(0x96FEBB04u32); /* fn identity */ melee_core::ct!("grOldPupupu_80210B50");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210B54(_arg: *mut HSD_GObj) { core::hint::black_box(0x92FEB4B8u32); /* fn identity */ melee_core::ct!("grOldPupupu_80210B54");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210B58(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x8EFEAE6Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210B58");
    melee_core::referee_native!(grOldPupupu_80210B58, [R(gobj, "HSD_GObj")], v, grOldPupupu_80210B58(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    Ground_InitMapCollAndAnim(gobj);
    (*gp).x11_flags.set_b012(1);
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210BB8(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x892375D3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210BB8");
    melee_core::referee_native!(grOldPupupu_80210BB8, [R(_gobj, "HSD_GObj")], i, grOldPupupu_80210BB8(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210BC0(_gobj: *mut HSD_GObj) {
    core::hint::black_box(0x8B213A62u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210BC0");
    melee_core::referee_native!(grOldPupupu_80210BC0, [R(_gobj, "HSD_GObj")], v, grOldPupupu_80210BC0(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    ext::lb_800115F4();
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210BE0(_arg: *mut HSD_GObj) { core::hint::black_box(0x172693F4u32); /* fn identity */ melee_core::ct!("grOldPupupu_80210BE0");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210BE4(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x13268DA8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210BE4");
    melee_core::referee_native!(grOldPupupu_80210BE4, [R(gobj, "HSD_GObj")], v, grOldPupupu_80210BE4(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    ext::HSD_JObjSetFlagsAll((*gobj).hsd_obj as *mut HSD_JObj, JOBJ_HIDDEN as u32);
    (*gp).x11_flags.set_b012(2);
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210C2C(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xCC6C9035u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210C2C");
    melee_core::referee_native!(grOldPupupu_80210C2C, [R(_gobj, "HSD_GObj")], i, grOldPupupu_80210C2C(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210C34(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x1B6F4B29u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210C34");
    melee_core::referee_native!(grOldPupupu_80210C34, [R(gobj, "HSD_GObj")], v, grOldPupupu_80210C34(gobj)); // referee: entry hook (gen_entry_hooks.py)
    if ext::grAnime_801C83D0(gobj, 0, 7) != 0 {
        ext::Ground_801C4A08(gobj);
    }
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210C78(_arg: *mut HSD_GObj) { core::hint::black_box(0x9F658D99u32); /* fn identity */ melee_core::ct!("grOldPupupu_80210C78");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210C7C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xD465E108u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210C7C");
    melee_core::referee_native!(grOldPupupu_80210C7C, [R(gobj, "HSD_GObj")], v, grOldPupupu_80210C7C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    let yp = yakumono_param;
    let x2 = (*yp).x2 as i32;
    let x0 = (*yp).x0 as i32;
    (*gp).u.oldpupupu2.xC4 = if x2 > x0 {
        x0.wrapping_add(if x2.wrapping_sub(x0) != 0 { ext::HSD_Randi(x2.wrapping_sub(x0)) } else { 0 })
    } else if x2 < x0 {
        x2.wrapping_add(if x0.wrapping_sub(x2) != 0 { ext::HSD_Randi(x0.wrapping_sub(x2)) } else { 0 })
    } else {
        x2
    } as i16;
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210D08(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xEA25BFF7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210D08");
    melee_core::referee_native!(grOldPupupu_80210D08, [R(_gobj, "HSD_GObj")], i, grOldPupupu_80210D08(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

/// `grOldPupupu_GetSpawnJObj` (file-local inline): `HSD_ASSERT(0x216, jobj)`
pub unsafe fn grOldPupupu_GetSpawnJObj(gobj: *mut HSD_GObj) -> *mut HSD_JObj {
    melee_core::ct!("grOldPupupu_GetSpawnJObj");
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    assert!(!jobj.is_null(), "HSD_ASSERT(0x216, jobj) groldpupupu.c");
    jobj
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80210D10(gobj: *mut HSD_GObj) {
    core::hint::black_box(0xDC236B56u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80210D10");
    melee_core::referee_native!(grOldPupupu_80210D10, [R(gobj, "HSD_GObj")], v, grOldPupupu_80210D10(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let mut cam_left: f32 = 0.0;
    let mut cam_right: f32 = 0.0;
    let mut cam_center: f32 = 0.0;
    let yp = yakumono_param;
    let gp = (*gobj).user_data as *mut Ground;
    let timer = (*gp).u.oldpupupu2.xC4;
    (*gp).u.oldpupupu2.xC4 = timer.wrapping_sub(1);
    if timer < 0 {
        let direction = ext::Ground_801C0498();
        let index = ext::HSD_Randi(10);
        let desc = grOp_803E67B0[index as usize];
        let count: i32 = if desc.x1 != 0 && ext::HSD_Randi(5) == 0 { 3 } else { 1 };
        ext::Camera_LogicBounds(&mut cam_left, &mut cam_center, &mut cam_right);
        let step: f32;
        let mut x: f32;
        if desc.x0 == 1 {
            step = -10.0;
            if cam_right < 200.0 {
                cam_right = 200.0;
            }
            // -((count * step) - (50 + cam_right)): the inner product-minus is fused
            x = -fmadds(count as f32, step, -(50.0 + cam_right));
        } else {
            step = 10.0;
            if cam_left > -200.0 {
                cam_left = -200.0;
            }
            x = -fmadds(count as f32, step, -(cam_left - 50.0));
        }
        let y;
        {
            let rand = ext::HSD_Randf();
            y = direction * fmadds((*yp).x4 as f32, fmadds(2.0, rand, -1.0), 20.0);
        }
        let z = -150.0 * direction;
        let mut i = 0;
        while i < count {
            let spawn = grOldPupupu_802108B4(2);
            if !spawn.is_null() {
                let jobj = grOldPupupu_GetSpawnJObj(spawn);
                HSD_JObjSetTranslateX(&mut *jobj, direction * x, &mut Dirty);
                HSD_JObjSetTranslateY(&mut *jobj, y, &mut Dirty);
                HSD_JObjSetTranslateZ(&mut *jobj, z, &mut Dirty);
                ext::grAnime_801C7FF8(spawn, 0, 7, 0, 40.0 * (i as f32), 1.0);
                ext::HSD_JObjClearFlagsAll(ext::Ground_801C3FA4(spawn, desc.x2 as i32), JOBJ_HIDDEN as u32);
            }
            x += step;
            i += 1;
        }

        let respawn = (*yp).x2 as i32;
        let min_respawn = (*yp).x0 as i32;
        let respawn = if respawn > min_respawn {
            min_respawn.wrapping_add(if respawn.wrapping_sub(min_respawn) != 0 { ext::HSD_Randi(respawn.wrapping_sub(min_respawn)) } else { 0 })
        } else if respawn < min_respawn {
            respawn.wrapping_add(if min_respawn.wrapping_sub(respawn) != 0 { ext::HSD_Randi(min_respawn.wrapping_sub(respawn)) } else { 0 })
        } else {
            respawn
        };
        (*gp).u.oldpupupu2.xC4 = respawn as i16;
    }
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_8021110C(_arg: *mut HSD_GObj) { core::hint::black_box(0x0782FA74u32); /* fn identity */ melee_core::ct!("grOldPupupu_8021110C");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211110(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x1480D054u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80211110");
    melee_core::referee_native!(grOldPupupu_80211110, [R(gobj, "HSD_GObj")], v, grOldPupupu_80211110(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    let jobj = (*gobj).hsd_obj as *mut HSD_JObj;
    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, 0);
    (*((*gobj).user_data as *mut Ground)).x10_flags.set_b2(0);
    ext::grMaterial_801C8858(jobj, 0x28000000);
    (*gp).x11_flags.set_b012(2);
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_8021118C(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0xB797973Cu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_8021118C");
    melee_core::referee_native!(grOldPupupu_8021118C, [R(_gobj, "HSD_GObj")], i, grOldPupupu_8021118C(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211194(_arg: *mut HSD_GObj) { core::hint::black_box(0x80950210u32); /* fn identity */ melee_core::ct!("grOldPupupu_80211194");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211198(_arg: *mut HSD_GObj) { core::hint::black_box(0x8C9514F4u32); /* fn identity */ melee_core::ct!("grOldPupupu_80211198");}

/// `randrange` (file-local inline)
pub unsafe fn randrange(min: i32, max: i32) -> i32 {
    melee_core::ct!("randrange");
    if min > max {
        let diff = min.wrapping_sub(max);
        let rng = if diff != 0 { ext::HSD_Randi(diff) } else { 0 };
        max.wrapping_add(rng)
    } else if min < max {
        let diff = max.wrapping_sub(min);
        let rng = if diff != 0 { ext::HSD_Randi(diff) } else { 0 };
        min.wrapping_add(rng)
    } else {
        min
    }
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_8021119C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x97952645u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_8021119C");
    melee_core::referee_native!(grOldPupupu_8021119C, [R(gobj, "HSD_GObj")], v, grOldPupupu_8021119C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    let yp = yakumono_param;
    ext::ftCo_800C06E8(gobj, 0xA, fn_802112F4 as usize as *mut c_void);
    (*gp).u.oldpupupu.xC4 = 0;
    (*gp).u.oldpupupu.xC8 = 0;
    (*gp).u.oldpupupu.xCC = 0;
    (*gp).u.oldpupupu.xD0 = randrange((*yp).xC, (*yp).x8);
    (*gp).u.oldpupupu.xD4 = 1;
    (*gp).u.oldpupupu.xE0 = 0;
    (*gp).u.oldpupupu.xD8 = 1;
    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, 0);
    (*gp).x11_flags.set_b012(1);
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211284(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x49BB5748u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80211284");
    melee_core::referee_native!(grOldPupupu_80211284, [R(_gobj, "HSD_GObj")], i, grOldPupupu_80211284(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_8021128C(vec: *mut Vec, max_x: f32, mut min_x: f32, max_y: f32, mut min_y: f32) -> i32 {
    core::hint::black_box(0xA0BBE03Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_8021128C");
    melee_core::referee_native!(grOldPupupu_8021128C, [P(vec, 12), F(max_x), F(min_x), F(max_y), F(min_y)], i, grOldPupupu_8021128C(vec, max_x, min_x, max_y, min_y)); // referee: entry hook (gen_entry_hooks.py)
    let max_x_actual: f32;
    let max_y_actual: f32;
    if max_x > min_x {
        max_x_actual = max_x;
    } else {
        max_x_actual = min_x;
        min_x = max_x;
    }
    if max_y > min_y {
        max_y_actual = max_y;
    } else {
        max_y_actual = min_y;
        min_y = max_y;
    }
    if min_x < (*vec).x && (*vec).x < max_x_actual {
        if min_y < (*vec).y && (*vec).y < max_y_actual {
            return 1;
        }
    }
    0
}

#[inline(never)]
pub unsafe extern "C" fn fn_802112F4(gobj: *mut HSD_GObj, fighter_gobj: *mut HSD_GObj, vel: *mut Vec3) -> i32 {
    core::hint::black_box(0x4FBF3B9Du32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("fn_802112F4");
    melee_core::referee_native!(fn_802112F4, [R(gobj, "HSD_GObj"), R(fighter_gobj, "HSD_GObj"), P(vel, 12)], i, fn_802112F4(gobj, fighter_gobj, vel)); // referee: entry hook (gen_entry_hooks.py)
    let mut pos = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let yp = yakumono_param;
    ext::ftLib_GetPos(fighter_gobj, &mut pos);
    (*vel).y = 0.0;
    (*vel).z = 0.0;

    let gp = (*gobj).user_data as *mut Ground;
    match (*gp).u.oldpupupu.xDC {
        1 => {
            if grOldPupupu_8021128C(&mut pos, (*yp).x1C, (*yp).x20, (*yp).x24, (*yp).x28) == 1 {
                (*vel).x = -(*yp).x10;
                return 1;
            }
        }
        2 => {
            if grOldPupupu_8021128C(&mut pos, (*yp).x18, (*yp).x14, (*yp).x24, (*yp).x28) == 1 {
                (*vel).x = (*yp).x10;
                return 1;
            }
        }
        _ => {}
    }

    (*vel).x = 0.0;
    0
}

/// `grOldPupupu_SyncSecondary` (file-local inline)
pub unsafe fn grOldPupupu_SyncSecondary(gobj: *mut HSD_GObj) {
    melee_core::ct!("grOldPupupu_SyncSecondary");
    let gp = (*gobj).user_data as *mut Ground;
    let other_gp = (*ext::Ground_GetMapGObj(1)).user_data as *mut Ground;
    (*other_gp).u.oldpupupu.xC4 = (*gp).u.oldpupupu.xC4;
    (*other_gp).u.oldpupupu.xC8 = (*gp).u.oldpupupu.xC8;
    (*other_gp).u.oldpupupu.xCC = 0;
    (*other_gp).u.oldpupupu.xD4 = (*gp).u.oldpupupu.xD8;
    (*other_gp).u.oldpupupu.xD0 = 1;
}

/// `grOldPupupu_Advance` (file-local inline)
pub unsafe fn grOldPupupu_Advance(gobj: *mut HSD_GObj) {
    melee_core::ct!("grOldPupupu_Advance");
    let gp = (*gobj).user_data as *mut Ground;
    (*gp).u.oldpupupu.xC4 = (*gp).u.oldpupupu.xC4.wrapping_add(1);
    if (*gp).u.oldpupupu.xC4 >= 3 {
        (*gp).u.oldpupupu.xC4 = 0;
    }
    (*gp).u.oldpupupu.xC8 = grOp_803E67D8[(*gp).u.oldpupupu.xC4 as usize];
    // Slippi "Frozen Stages" (Frozen All/Core/1.asm writes grOp_803E67D8[2] @ 803E67E0): the wind state (2) never comes
    if (*gp).u.oldpupupu.xC8 == 2 && melee_core::codes::on(melee_core::codes::FROZEN_STAGES) {
        (*gp).u.oldpupupu.xC8 = 0;
    }
    (*gp).u.oldpupupu.xD4 = 1;
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_802113E0(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x3F20A62Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_802113E0");
    melee_core::referee_native!(grOldPupupu_802113E0, [R(gobj, "HSD_GObj")], v, grOldPupupu_802113E0(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    let yp = yakumono_param;

    if (grOp_804D6A9C as usize as i32) == 0 {
        // MELEE_WHISPY_LOG=1: the stage frame (xE0) of each wind start (xDC set on the frame before), to compare Whispy's
        // timing between runs; Slippi's SendDreamlandInfo (cmd 0x40) records the same change
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if (*gp).u.oldpupupu.xDC != 0 && *ON.get_or_init(|| std::env::var_os("MELEE_WHISPY_LOG").is_some()) {
            static mut LAST: u32 = u32::MAX;
            let f = (*gp).u.oldpupupu.xE0 as u32;
            if LAST.wrapping_add(1) != f {
                eprintln!("whispy: wind {} from stage frame {f}", (*gp).u.oldpupupu.xDC);
            }
            LAST = f;
        }
        (*gp).u.oldpupupu.xE0 = (*gp).u.oldpupupu.xE0.wrapping_add(1);
        (*gp).u.oldpupupu.xDC = 0;

        match (*gp).u.oldpupupu.xC8 {
            0 => {
                if (*gp).u.oldpupupu.xD4 != 0 {
                    (*gp).u.oldpupupu.xD4 = 0;
                    (*gp).u.oldpupupu.xCC = 0;
                    (*gp).u.oldpupupu.xD0 = randrange((*yp).xC, (*yp).x8);
                    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48C8[(*gp).u.oldpupupu.xCC as usize][(*gp).u.oldpupupu.xD8 as usize]);
                    grOldPupupu_SyncSecondary(gobj);
                    (*gp).u.oldpupupu.xCC = randrange(f2i32((*yp).x30 as f64), f2i32((*yp).x2C as f64));
                }

                (*gp).u.oldpupupu.xD0 = (*gp).u.oldpupupu.xD0.wrapping_sub(1);
                if ext::grAnime_801C83D0(gobj, 0, 7) != 0 {
                    if (*gp).u.oldpupupu.xD0 > 0 {
                        (*gp).u.oldpupupu.xCC = (*gp).u.oldpupupu.xCC.wrapping_sub(1);
                        if (*gp).u.oldpupupu.xCC <= 0 {
                            (*gp).u.oldpupupu.xCC = 0;
                            ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48C8[(*gp).u.oldpupupu.xCC as usize][(*gp).u.oldpupupu.xD8 as usize]);
                            (*gp).u.oldpupupu.xCC = randrange(f2i32((*yp).x30 as f64), f2i32((*yp).x2C as f64));
                        }
                        grOldPupupu_SyncSecondary(gobj);
                        return;
                    }

                    {
                        grOldPupupu_Advance(gobj);
                        // grOldPupupu_SyncSecondary would recolor gp here (the C spells it out)
                        let gp = (*gobj).user_data as *mut Ground;
                        let other_gp = (*ext::Ground_GetMapGObj(1)).user_data as *mut Ground;
                        (*other_gp).u.oldpupupu.xC4 = (*gp).u.oldpupupu.xC4;
                        (*other_gp).u.oldpupupu.xC8 = (*gp).u.oldpupupu.xC8;
                        (*other_gp).u.oldpupupu.xCC = 0;
                        (*other_gp).u.oldpupupu.xD4 = (*gp).u.oldpupupu.xD8;
                        (*other_gp).u.oldpupupu.xD0 = 1;
                        return;
                    }
                }
            }

            1 => {
                if (*gp).u.oldpupupu.xD4 != 0 {
                    let mut pos = Vec3 { x: 0.0, y: 0.0, z: 0.0 };

                    (*gp).u.oldpupupu.xCC = 0;
                    HSD_JObjGetTranslation(&*((*gobj).hsd_obj as *mut HSD_JObj), &mut pos);
                    let side: i32 = if ext::ftLib_GetOpponentsDir(&mut pos, null_mut()) == 1.0 { 1 } else { 0 };
                    let side_f = side as f32;
                    if ((*gp).u.oldpupupu.xD8 as f32) == side_f {
                        (*gp).u.oldpupupu.xC8 = 2;
                        (*gp).u.oldpupupu.xD4 = 0;
                        (*gp).u.oldpupupu.xCC = 0;
                        (*gp).u.oldpupupu.xD0 = 0;
                        ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48D0[(*gp).u.oldpupupu.xCC as usize][(*gp).u.oldpupupu.xD8 as usize]);
                        grOldPupupu_Advance(gobj);
                        grOldPupupu_SyncSecondary(gobj);
                        grOldPupupu_SyncSecondary(gobj);
                    } else {
                        (*gp).u.oldpupupu.xD8 = f2i32(side_f as f64);
                        (*gp).u.oldpupupu.xD4 = 0;
                        (*gp).u.oldpupupu.xCC = 0;
                        (*gp).u.oldpupupu.xD0 = 0;
                        ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48D8[(*gp).u.oldpupupu.xCC as usize][(*gp).u.oldpupupu.xD8 as usize]);
                        grOldPupupu_SyncSecondary(gobj);
                    }
                }

                if (*gp).u.oldpupupu.xC8 == 1 && ext::grAnime_801C83D0(gobj, 0, 7) != 0 {
                    grOldPupupu_Advance(gobj);
                    grOldPupupu_SyncSecondary(gobj);
                    return;
                }
            }

            2 => {
                if (*gp).u.oldpupupu.xD4 != 0 {
                    (*gp).u.oldpupupu.xD4 = 0;
                    (*gp).u.oldpupupu.xCC = 0;
                    (*gp).u.oldpupupu.xD0 = 0;
                    ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48D0[(*gp).u.oldpupupu.xCC as usize][(*gp).u.oldpupupu.xD8 as usize]);
                    grOldPupupu_SyncSecondary(gobj);
                }

                if ext::grAnime_801C83D0(gobj, 0, 7) == 0 {
                    (*gp).u.oldpupupu.xD0 = (*gp).u.oldpupupu.xD0.wrapping_add(1);
                    if (*gp).u.oldpupupu.xD0 == 0x2D {
                        ext::lbAudioAx_800237A8(if (*gp).u.oldpupupu.xD8 == 0 { 0x72BF0 } else { 0x72BF1 }, 0x7F, 0x40);
                    }
                    if (*gp).u.oldpupupu.xD0 > 0x2D && (*gp).u.oldpupupu.xD0 < 0x140 {
                        ext::Camera_RequestQuake(QuakeKind_Loop as _, null_mut());
                        (*gp).u.oldpupupu.xDC = (*gp).u.oldpupupu.xD8.wrapping_add(1);
                        if ((*gp).u.oldpupupu.xD0 % 10) == 0 {
                            let gp = (*gobj).user_data as *mut Ground;
                            if (*gp).u.oldpupupu.xD8 == 0 {
                                ext::lb_80011A50(
                                    (&raw mut grOp_803E67E4 as *mut Vec3).add((*gp).u.oldpupupu.xD8 as usize), 0xF, 0.5, 0.0, 0.0,
                                    (*yp).x20, (*yp).x24, (*yp).x1C, (*yp).x28,
                                );
                            } else {
                                ext::lb_80011A50(
                                    (&raw mut grOp_803E67E4 as *mut Vec3).add((*gp).u.oldpupupu.xD8 as usize), 0xF, 0.5, 0.0, 0.0,
                                    (*yp).x14, (*yp).x24, (*yp).x18, (*yp).x28,
                                );
                            }
                            return;
                        }
                    }
                } else {
                    grOldPupupu_Advance(gobj);
                    grOldPupupu_SyncSecondary(gobj);
                }
            }
            _ => {}
        }
    }
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211C0C(_arg: *mut HSD_GObj) { core::hint::black_box(0x88C7F2DAu32); /* fn identity */ melee_core::ct!("grOldPupupu_80211C0C");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211C10(_arg: *mut HSD_GObj) { core::hint::black_box(0x11C4F8EEu32); /* fn identity */ melee_core::ct!("grOldPupupu_80211C10");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211C14(_gobj: *mut HSD_GObj) -> i32 {
    core::hint::black_box(0x15C4FF3Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80211C14");
    melee_core::referee_native!(grOldPupupu_80211C14, [R(_gobj, "HSD_GObj")], i, grOldPupupu_80211C14(_gobj)); // referee: entry hook (gen_entry_hooks.py)
    0
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211C1C(gobj: *mut HSD_GObj) {
    core::hint::black_box(0x60C5754Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80211C1C");
    melee_core::referee_native!(grOldPupupu_80211C1C, [R(gobj, "HSD_GObj")], v, grOldPupupu_80211C1C(gobj)); // referee: entry hook (gen_entry_hooks.py)
    let gp = (*gobj).user_data as *mut Ground;
    let other_gp = (*ext::Ground_GetMapGObj(7)).user_data as *mut Ground;

    if (*other_gp).u.oldpupupu.xC8 == 2 && (*other_gp).u.oldpupupu.xD4 != 0 {
        ext::grAnime_801C8138(gobj, (*gp).map_id as i32, grOp_804D48E0[(*other_gp).u.oldpupupu.xCC as usize][(*other_gp).u.oldpupupu.xD8 as usize]);
    }
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211C9C(_arg: *mut HSD_GObj) { core::hint::black_box(0x30B1A203u32); /* fn identity */ melee_core::ct!("grOldPupupu_80211C9C");}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211CA0(_gobj: i32) -> *mut melee_types::lbColl_80008D30_arg1 {
    core::hint::black_box(0x10FE85BEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80211CA0");
    null_mut()
}

#[inline(never)]
pub unsafe extern "C" fn grOldPupupu_80211CA8(a: *mut Vec3, _arg: i32, joint: *mut HSD_JObj) -> i32 {
    core::hint::black_box(0x08FE7926u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("grOldPupupu_80211CA8");
    melee_core::referee_native!(grOldPupupu_80211CA8, [P(a, 12), I(_arg), R(joint, "HSD_JObj")], i, grOldPupupu_80211CA8(a, _arg, joint)); // referee: entry hook (gen_entry_hooks.py)
    let mut b = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    ext::lb_8000B1CC(joint, null_mut(), &mut b);
    if (*a).y > b.y {
        1
    } else {
        0
    }
}

// ---- folded from groldpupupu.rs (consolidation steps 21/22) ----
/// grOldPupupu_80210888_fp (gr/groldpupupu.c:164)
    pub unsafe extern "C" fn grOldPupupu_80210888_fp() { let c = c(); c.grzakogenerator_801cae04(core::ptr::null_mut()); }

// ---- folded from leaves.rs (consolidation steps 21/22) ----
/// grOldPupupu_8021128C (gr/groldpupupu.c); same body as grGreens_80213AB4.
pub fn groldpupupu_8021128c(v: &Vec3_leaves, max_x: f32, min_x: f32, max_y: f32, min_y: f32) -> bool {
    melee_core::ct!("groldpupupu_8021128c");
    in_box(v, max_x, min_x, max_y, min_y)
}

// ---- folded from groldpupupu.rs (consolidation steps 21/22) ----
/// grOldPupupu_802108AC_fp (gr/groldpupupu.c:169)
    pub extern "C" fn grOldPupupu_802108AC_fp() -> i32 { 0 }

/// grOldPupupu_802109C8_fp (gr/groldpupupu.c:216)
    pub extern "C" fn grOldPupupu_802109C8_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80210A1C_fp (gr/groldpupupu.c:235)
    pub extern "C" fn grOldPupupu_80210A1C_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80210B48_fp (gr/groldpupupu.c:275)
    pub extern "C" fn grOldPupupu_80210B48_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80210BB8_fp (gr/groldpupupu.c:292)
    pub extern "C" fn grOldPupupu_80210BB8_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80210C2C_fp (gr/groldpupupu.c:311)
    pub extern "C" fn grOldPupupu_80210C2C_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80210D08_fp (gr/groldpupupu.c:339)
    pub extern "C" fn grOldPupupu_80210D08_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_8021118C_fp (gr/groldpupupu.c:456)
    pub extern "C" fn grOldPupupu_8021118C_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80211284_fp (gr/groldpupupu.c:500)
    pub extern "C" fn grOldPupupu_80211284_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80211C14_fp (gr/groldpupupu.c:750)
    pub extern "C" fn grOldPupupu_80211C14_fp(a0: *mut HSD_GObj) -> i32 { 0 }

/// grOldPupupu_80211CA0_fp (gr/groldpupupu.c:770)
    pub extern "C" fn grOldPupupu_80211CA0_fp(a0: i32) -> *mut melee_types::lbColl_80008D30_arg1 { core::ptr::null_mut() }
