//! src/melee/ft/ftcmdscript.c: the CPU command-script interpreter (ftCo_800B3E04) and the
//! script buffer writers. Float->s8 stores follow gwtool's lowering: saturate to i32, then
//! truncate (`(x as i32) as i8`). No fused sites.
#![allow(non_snake_case, static_mut_refs, non_upper_case_globals)]

use crate::types::*;
use melee_runtime::gekko::{cosf, sinf};

pub mod ext {
    use crate::types::*;
    /// TODO(move-to-core ftdata) `Fighter_804D64FC` (PlCo CPU tables; set by Fighter_LoadCommonData).
    pub use melee_runtime::shared::Fighter_804D64FC;
    pub static mut LB_8000D008: Option<fn(f32, f32) -> f32> = None;
    /// `lb_8000D008` (atan2 with dead zone), ported in melee_modes::lb (upward crate): hook.
    pub fn lb_8000D008(y: f32, x: f32) -> f32 {
        match unsafe { LB_8000D008 } {
            Some(f) => f(y, x),
            None => { return unsafe { melee_runtime::tu::lb_00CE::lb_8000D008(y as _, x as _) as _ }; },
        }
    }
}

#[inline(always)]
fn s8f(x: f32) -> i8 {
    (melee_core::ppc::fctiwz_f32(x)) as i8
}

const BUF_LEN: usize = 256;

/// `ftCo_800B3E04`: step the CPU command script by one frame.
pub fn ftco_800b3e04(fp: &mut Fighter) {
    melee_core::ct!("ftco_800b3e04");
    melee_core::referee_native!(ftCo_800B3E04, [R(fp as *const _ as *mut u8, "Fighter")], v, ftco_800b3e04(fp)); // referee: entry hook (gen_entry_hooks.py)
    let pos = fp.cur_pos;
    let facing = fp.facing_dir;
    let motion_id = fp.motion_id;
    let data = &mut fp.cpu;
    if data.csP.is_null() || data.command_duration == 0 {
        return;
    }
    data.command_duration -= 1;
    if data.command_duration != 0 {
        return;
    }
    let base = data.buffer.as_mut_ptr();
    let mut cur = data.csP;
    if (data.csP as usize) < base as usize || (data.csP as usize) >= base as usize + BUF_LEN {
        panic!("csP is bad address");
    }
    macro_rules! next {
        () => {{
            let v = unsafe { *cur };
            cur = unsafe { cur.add(1) };
            v
        }};
    }
    let pa = HSD_PAD_A as u32;
    let pb = HSD_PAD_B as u32;
    let px = HSD_PAD_X as u32;
    let py = HSD_PAD_Y as u32;
    while data.command_duration == 0 {
        let c = next!() as u8 as u32;
        match c {
            CpuCmd_PressA => data.buttons |= pa,
            CpuCmd_ReleaseA => data.buttons &= !pa,
            CpuCmd_PressB => data.buttons |= pb,
            CpuCmd_ReleaseB => data.buttons &= !pb,
            CpuCmd_PressX => data.buttons |= px,
            CpuCmd_ReleaseX => data.buttons &= !px,
            CpuCmd_PressY => data.buttons |= py,
            CpuCmd_ReleaseY => data.buttons &= !py,
            CpuCmd_PressStart => data.buttons |= HSD_PAD_START as u32,
            CpuCmd_ReleaseStart => data.buttons &= !(HSD_PAD_START as u32),
            CpuCmd_PressR => {
                data.rtrigger = 0xFF;
                data.buttons |= HSD_PAD_R as u32;
            }
            CpuCmd_ReleaseR => {
                data.rtrigger = 0;
                data.buttons &= !(HSD_PAD_R as u32);
            }
            CpuCmd_PressL => data.buttons |= HSD_PAD_L as u32,
            CpuCmd_ReleaseL => data.buttons &= !(HSD_PAD_L as u32),
            CpuCmd_PressZ => data.buttons |= HSD_PAD_Z as u32,
            CpuCmd_ReleaseZ => data.buttons &= !(HSD_PAD_Z as u32),
            CpuCmd_PressUp => data.buttons |= HSD_PAD_DPADUP as u32,
            CpuCmd_ReleaseUp => data.buttons &= !(HSD_PAD_DPADUP as u32),
            CpuCmd_PressDown => data.buttons |= HSD_PAD_DPADDOWN as u32,
            CpuCmd_ReleaseDown => data.buttons &= !(HSD_PAD_DPADDOWN as u32),
            CpuCmd_PressRight => data.buttons |= HSD_PAD_DPADRIGHT as u32,
            CpuCmd_ReleaseRight => data.buttons &= !(HSD_PAD_DPADRIGHT as u32),
            CpuCmd_PressLeft => data.buttons |= HSD_PAD_DPADLEFT as u32,
            CpuCmd_ReleaseLeft => data.buttons &= !(HSD_PAD_DPADLEFT as u32),
            CpuCmd_PressAFor => {
                data.buttons |= pa;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_ReleaseAFor => {
                data.buttons &= !pa;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_PressBFor => {
                data.buttons |= pb;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_ReleaseBFor => {
                data.buttons &= !pb;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_PressXFor => {
                data.buttons |= px;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_ReleaseXFor => {
                data.buttons &= !px;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_PressYFor => {
                data.buttons |= py;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_ReleaseYFor => {
                data.buttons &= !py;
                data.command_duration = next!() as u8 as u32;
            }
            CpuCmd_SetLstickX => data.lstick.x = next!(),
            CpuCmd_SetLstickY => data.lstick.y = next!(),
            CpuCmd_SetCstickX => data.cstick.x = next!(),
            CpuCmd_SetCstickY => data.cstick.y = next!(),
            CpuCmd_SetRtrigger => data.rtrigger = next!() as u8,
            CpuCmd_SetLtrigger => data.ltrigger = next!() as u8,
            CpuCmd_ReleaseAll => data.buttons = 0,
            CpuCmd_WaitFor => data.command_duration = next!() as u8 as u32,
            CpuCmd_LstickTowardDestination => {
                let magnitude = next!() as i32;
                let angle = ext::lb_8000D008(data.x54.y - pos.y, data.x54.x - pos.x);
                data.lstick.x = s8f(magnitude as f32 * cosf(angle));
                data.lstick.y = s8f(magnitude as f32 * sinf(angle));
            }
            CpuCmd_LstickXTowardDestination => {
                let v = next!();
                data.lstick.x = if data.x54.x > pos.x { v } else { v.wrapping_neg() };
            }
            CpuCmd_LstickTowardFighter => {
                let magnitude = next!() as i32;
                let target = data.x44;
                if !target.is_null() {
                    let tp = unsafe { (*target).cur_pos };
                    let angle = ext::lb_8000D008(tp.y - pos.y, tp.x - pos.x);
                    data.lstick.x = s8f(magnitude as f32 * cosf(angle));
                    data.lstick.y = s8f(magnitude as f32 * sinf(angle));
                }
            }
            CpuCmd_LstickXTowardFighter => {
                let target = data.x44;
                let mut stick_x = next!();
                if !target.is_null() {
                    if unsafe { (*target).cur_pos.x } < pos.x {
                        stick_x = stick_x.wrapping_neg();
                    }
                    data.lstick.x = stick_x;
                }
            }
            CpuCmd_LstickXForward => {
                let v = next!();
                data.lstick.x = if facing as f64 >= 0.0 { v } else { v.wrapping_neg() };
            }
            CpuCmd_WaitIfMotionId => {
                let m = next!() as u8;
                if motion_id as i64 == m as i64 {
                    data.command_duration = 1;
                    return;
                }
            }
            CpuCmd_Unk0x93 => data.x18 = next!() as u8 as i32,
            CpuCmd_LstickTowardDestinationClamped => {
                let a = next!() as i32;
                let b = next!() as i32;
                let angle = ext::lb_8000D008(data.x54.y - pos.y, data.x54.x - pos.x);
                let mut x = data.lstick.x as i32 + s8f(a as f32 * cosf(angle)) as i32;
                let cx = s8f(b as f32 * cosf(angle)) as i32;
                if x > cx {
                    x = cx;
                } else if x < -cx {
                    x = -cx;
                }
                data.lstick.x = x as i8;
                let mut y = data.lstick.y as i32 + s8f(a as f32 * sinf(angle)) as i32;
                let cy = s8f(b as f32 * sinf(angle)) as i32;
                if y > cy {
                    y = cy;
                }
                if y < -cy {
                    y = -cy;
                }
                data.lstick.y = y as i8;
            }
            CpuCmd_LstickXTowardDestinationClamped | CpuCmd_LstickForwardClamped => {
                let dx = next!() as i32;
                let clamp = next!() as i32;
                let fwd = if c == CpuCmd_LstickForwardClamped { facing as f64 > 0.0 } else { data.x54.x > pos.x };
                let mut x = if fwd { data.lstick.x as i32 + dx } else { data.lstick.x as i32 - dx };
                if x > clamp {
                    x = clamp;
                } else if x < -clamp {
                    x = -clamp;
                }
                data.lstick.x = x as i8;
            }
            CpuCmd_Done => {
                data.command_duration = 0;
                data.csP = core::ptr::null_mut();
                return;
            }
            _ => {}
        }
    }
    data.csP = cur;
}

/// `ftCo_800B462C`: reset the script write position.
pub fn ftco_800b462c(fp: &mut Fighter) {
    melee_core::ct!("ftco_800b462c");
    melee_core::referee_native!(ftCo_800B462C, [R(fp as *const _ as *mut u8, "Fighter")], v, ftco_800b462c(fp)); // referee: entry hook (gen_entry_hooks.py)
    fp.cpu.write_pos = fp.cpu.buffer.as_mut_ptr();
}

/// `ftCo_800B463C`: append one byte to the script buffer.
pub fn ftco_800b463c(fp: &mut Fighter, cmd: u8) {
    melee_core::ct!("ftco_800b463c");
    melee_core::referee_native!(ftCo_800B463C, [R(fp as *const _ as *mut u8, "Fighter"), I(cmd)], v, ftco_800b463c(fp, cmd)); // referee: entry hook (gen_entry_hooks.py)
    let data = &mut fp.cpu;
    if data.write_pos as usize >= data.buffer.as_ptr() as usize + BUF_LEN {
        panic!("command script buffer over flow!");
    }
    unsafe {
        *data.write_pos = cmd as i8;
        data.write_pos = data.write_pos.add(1);
    }
}

/// `ftCo_800B46B8`.
pub fn ftco_800b46b8(fp: &mut Fighter, cmd: u8, arg: u8) {
    melee_core::ct!("ftco_800b46b8");
    melee_core::referee_native!(ftCo_800B46B8, [R(fp as *const _ as *mut u8, "Fighter"), I(cmd), I(arg)], v, ftco_800b46b8(fp, cmd, arg)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b463c(fp, cmd);
    ftco_800b463c(fp, arg);
}

/// `ftCo_800B4778`.
pub fn ftco_800b4778(fp: &mut Fighter, cmd: u8, arg1: u8, arg2: u8) {
    melee_core::ct!("ftco_800b4778");
    melee_core::referee_native!(ftCo_800B4778, [R(fp as *const _ as *mut u8, "Fighter"), I(cmd), I(arg1), I(arg2)], v, ftco_800b4778(fp, cmd, arg1, arg2)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b463c(fp, cmd);
    ftco_800b463c(fp, arg1);
    ftco_800b463c(fp, arg2);
}

/// `ftCo_800B4880`: copy script `script_idx` from the loaded table into the buffer.
pub fn ftco_800b4880(fp: &mut Fighter, script_idx: i32) {
    melee_core::ct!("ftco_800b4880");
    melee_core::referee_native!(ftCo_800B4880, [R(fp as *const _ as *mut u8, "Fighter"), I(script_idx)], v, ftco_800b4880(fp, script_idx)); // referee: entry hook (gen_entry_hooks.py)
    let t = unsafe { ext::Fighter_804D64FC };
    assert!(!t.is_null(), "TODO Fighter_804D64FC not loaded");
    unsafe {
        let mut cmd = *(*t).cmdscripts.offset(script_idx as isize);
        while *cmd as u32 != CpuCmd_Done {
            ftco_800b463c(fp, *cmd);
            if *cmd as u32 > CpuCmd_OneArgEnd {
                cmd = cmd.add(1);
                ftco_800b463c(fp, *cmd);
            }
            if *cmd as u32 > CpuCmd_ZeroArgEnd {
                cmd = cmd.add(1);
                ftco_800b463c(fp, *cmd);
            }
            cmd = cmd.add(1);
        }
        ftco_800b463c(fp, *cmd);
    }
}

/// `ftCo_800B49F4`: terminate the script and start running it.
pub fn ftco_800b49f4(fp: &mut Fighter) {
    melee_core::ct!("ftco_800b49f4");
    melee_core::referee_native!(ftCo_800B49F4, [R(fp as *const _ as *mut u8, "Fighter")], v, ftco_800b49f4(fp)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b463c(fp, CpuCmd_Done as u8);
    fp.cpu.csP = fp.cpu.buffer.as_mut_ptr();
    fp.cpu.command_duration = 1;
}

/// `ftCo_800B4A78`: clear the CPU inputs and the script.
pub fn ftco_800b4a78(fp: &mut Fighter) {
    melee_core::ct!("ftco_800b4a78");
    melee_core::referee_native!(ftCo_800B4A78, [R(fp as *const _ as *mut u8, "Fighter")], v, ftco_800b4a78(fp)); // referee: entry hook (gen_entry_hooks.py)
    let data = &mut fp.cpu;
    data.buttons = 0;
    data.lstick.x = 0;
    data.lstick.y = 0;
    data.cstick.x = 0;
    data.cstick.y = 0;
    data.rtrigger = 0;
    data.ltrigger = 0;
    data.csP = core::ptr::null_mut();
    data.command_duration = 0;
    ftco_800b462c(fp);
}

// C-named entry points for the generated CPU AI (tu::ftCo_0A01).
pub unsafe fn ftCo_800B3E04(fp: *mut Fighter) {
    melee_core::ct!("ftCo_800B3E04");
    melee_core::referee_native!(ftCo_800B3E04, [R(fp, "Fighter")], v, ftCo_800B3E04(fp)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b3e04(&mut *fp)
}
pub unsafe fn ftCo_800B462C(fp: *mut Fighter) {
    melee_core::ct!("ftCo_800B462C");
    melee_core::referee_native!(ftCo_800B462C, [R(fp, "Fighter")], v, ftCo_800B462C(fp)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b462c(&mut *fp)
}
pub unsafe fn ftCo_800B463C(fp: *mut Fighter, cmd: u8) {
    melee_core::ct!("ftCo_800B463C");
    melee_core::referee_native!(ftCo_800B463C, [R(fp, "Fighter"), I(cmd)], v, ftCo_800B463C(fp, cmd)); // referee: entry hook (gen_entry_hooks.py)
    cpu_trace(fp, "800B463C", &[cmd]); ftco_800b463c(&mut *fp, cmd)
}
pub unsafe fn ftCo_800B46B8(fp: *mut Fighter, cmd: u8, arg: u8) {
    melee_core::ct!("ftCo_800B46B8");
    melee_core::referee_native!(ftCo_800B46B8, [R(fp, "Fighter"), I(cmd), I(arg)], v, ftCo_800B46B8(fp, cmd, arg)); // referee: entry hook (gen_entry_hooks.py)
    cpu_trace(fp, "800B46B8", &[cmd, arg]); ftco_800b46b8(&mut *fp, cmd, arg)
}
pub unsafe fn ftCo_800B4778(fp: *mut Fighter, cmd: u8, a1: u8, a2: u8) {
    melee_core::ct!("ftCo_800B4778");
    melee_core::referee_native!(ftCo_800B4778, [R(fp, "Fighter"), I(cmd), I(a1), I(a2)], v, ftCo_800B4778(fp, cmd, a1, a2)); // referee: entry hook (gen_entry_hooks.py)
    cpu_trace(fp, "800B4778", &[cmd, a1, a2]); ftco_800b4778(&mut *fp, cmd, a1, a2)
}

/// `MELEE_CPU_TRACE=1`: every CPU command push on stderr (engine frame, player, pusher, bytes), the Rust side of a
/// Dolphin `PROBE_AT=800B463C,800B46B8,800B4778` run (frame there = engine frame + 1 less the playback offset; compare
/// by slippi frame).
fn cpu_trace(fp: *mut Fighter, f: &str, b: &[u8]) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("MELEE_CPU_TRACE").is_some()) {
        let frame = melee_core::ct::DBG_FRAME.load(core::sync::atomic::Ordering::Relaxed);
        eprintln!("cputrace frame={} p{} {} {:02x?}", frame, unsafe { (*fp).player_idx }, f, b);
    }
}
/// `MELEE_CPU_TRACE=1`: one `cpub18` line per behaviour 18 (`ftCo_800AC5A0`) stick push pair.
pub fn cpu_trace_b18(fp: *mut Fighter, near_zero: bool) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("MELEE_CPU_TRACE").is_some()) {
        let frame = melee_core::ct::DBG_FRAME.load(core::sync::atomic::Ordering::Relaxed);
        eprintln!("cpub18 frame={} p{} near_zero={}", frame, unsafe { (*fp).player_idx }, near_zero as u8);
    }
}
pub unsafe fn ftCo_800B4880(fp: *mut Fighter, idx: i32) {
    melee_core::ct!("ftCo_800B4880");
    melee_core::referee_native!(ftCo_800B4880, [R(fp, "Fighter"), I(idx)], v, ftCo_800B4880(fp, idx)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b4880(&mut *fp, idx)
}
pub unsafe fn ftCo_800B49F4(fp: *mut Fighter) {
    melee_core::ct!("ftCo_800B49F4");
    melee_core::referee_native!(ftCo_800B49F4, [R(fp, "Fighter")], v, ftCo_800B49F4(fp)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b49f4(&mut *fp)
}
pub unsafe fn ftCo_800B4A78(fp: *mut Fighter) {
    melee_core::ct!("ftCo_800B4A78");
    melee_core::referee_native!(ftCo_800B4A78, [R(fp, "Fighter")], v, ftCo_800B4A78(fp)); // referee: entry hook (gen_entry_hooks.py)
    ftco_800b4a78(&mut *fp)
}
