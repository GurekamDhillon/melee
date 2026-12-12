//! Clean-footage playback masks (owner request Dec 11): `--hide-names` / `MELEE_HIDE_NAMES=1` hides player identity,
//! `--hide-hud` / `MELEE_HIDE_HUD=1` hides the whole retail HUD (and implies hide-names). Used by `melee clip`, Slippi
//! replay playback and netplay spectating; the callers decide where it applies (melee/src/hide.rs).
//!
//! Render only, by construction. Every switch here sits at a GX-link (render) callback, never a proc:
//! * the retail mask seam `Ui_RetailHidden` (pc/platform/gw_ui_retail_ids.h; the TUs check it at their GXLink sites
//!   only: "hides this element's render only (never its proc)", iftime.rs), which `seams_gen` otherwise binds to
//!   "nothing hidden";
//! * the per-TU `HSD_GObj_JObjCallback` hook of if_2F6E (the GO! / GAME! / TIME! banners) and if_2F72 (the HUD's
//!   stock-change models): both TUs pass that callee to `GObj_SetupGXLink` only, so the hook runs in the render pass.
//!
//! Deliberately NOT used: `ifAll_HideHUD` / `WB_RENDER_HUD`. `ifAll_IsHUDHidden` feeds `ifMagnify_IsHUDVisible`,
//! which `ifMagnify_UpdateLogicOffscreen` reads in the logic step (the fighters' off-camera flags): it would change
//! the simulation.
//!
//! With both masks off every hook answers exactly what the default does (nothing hidden; the plain JObj callback).
use std::sync::atomic::{AtomicBool, Ordering};

static HIDE_NAMES: AtomicBool = AtomicBool::new(false);
static HIDE_HUD: AtomicBool = AtomicBool::new(false);

/// `AT_RE_*` ids (pc/platform/gw_ui_retail_ids.h).
const AT_RE_HUD_DAMAGE: i32 = 0;
const AT_RE_HUD_STOCK: i32 = 1;
const AT_RE_HUD_TIMER: i32 = 2;
const AT_RE_HUD_NAMETAG: i32 = 3;
const AT_RE_HUD_MAGNIFY: i32 = 4;
const AT_RE_HUD_COIN: i32 = 5;
const AT_RE_HUD_PRIZE: i32 = 6;
const AT_RE_HUD_HAZARD: i32 = 7;

/// Set the masks (`hud` implies `names`). Any time: the hooks read them per draw.
pub fn set(names: bool, hud: bool) {
    HIDE_HUD.store(hud, Ordering::Relaxed);
    HIDE_NAMES.store(names || hud, Ordering::Relaxed);
}

/// Player identity hidden (hide-names, or hide-hud).
pub fn names() -> bool {
    HIDE_NAMES.load(Ordering::Relaxed)
}

/// The whole HUD hidden.
pub fn hud() -> bool {
    HIDE_HUD.load(Ordering::Relaxed)
}

/// Which retail elements the masks hide. NAMETAG is the overhead plate (P1..P4 / CPU pointer, a name tag, Slippi
/// online's display names): identity. The rest is the gameplay HUD.
pub fn retail_hidden(id: i32) -> bool {
    match id {
        AT_RE_HUD_NAMETAG => names(),
        AT_RE_HUD_DAMAGE | AT_RE_HUD_STOCK | AT_RE_HUD_TIMER | AT_RE_HUD_MAGNIFY | AT_RE_HUD_COIN | AT_RE_HUD_PRIZE | AT_RE_HUD_HAZARD => hud(),
        // the pause panel and the Trophy Gallery: not HUD, never masked here
        _ => false,
    }
}

fn ui_retail_hidden(id: i32) -> i32 {
    retail_hidden(id) as i32
}

unsafe extern "C" fn ui_retail_hidden_c(id: i32) -> i32 {
    retail_hidden(id) as i32
}

/// The banner / stock-change models' render callback: drawn unless the HUD is hidden.
fn hud_jobj_callback(gobj: *mut melee_types::HSD_GObj, pass: isize) {
    if hud() {
        return;
    }
    unsafe { melee_runtime::tu::gobj::HSD_GObj_JObjCallback(gobj, pass as _) }
}

/// Bind the seams (seams::install, before `seams_gen` fills the rest with "nothing hidden").
pub fn install() {
    unsafe {
        use melee_world::tu as t;
        t::ifstatus::ext::hook::Ui_RetailHidden = Some(ui_retail_hidden);
        t::ifstock::ext::hook::Ui_RetailHidden = Some(ui_retail_hidden);
        t::iftime::ext::hook::Ui_RetailHidden = Some(ui_retail_hidden);
        t::ifnametag::ext::hook::Ui_RetailHidden = Some(ui_retail_hidden);
        t::ifmagnify::ext::hook::Ui_RetailHidden = Some(ui_retail_hidden);
        t::ifprize::ext::hook::Ui_RetailHidden = Some(ui_retail_hidden);
        t::ifhazard::ext::hook::Ui_RetailHidden = Some(ui_retail_hidden);
        t::ifcoget::ext::H_Ui_RetailHidden = Some(ui_retail_hidden_c);
        t::if_2F6E::ext::hook::HSD_GObj_JObjCallback = Some(hud_jobj_callback);
        t::if_2F72::ext::hook::HSD_GObj_JObjCallback = Some(hud_jobj_callback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        set(false, false);
        assert!((0..12).all(|i| !retail_hidden(i)));
        set(true, false);
        assert!(retail_hidden(AT_RE_HUD_NAMETAG));
        assert!(!retail_hidden(AT_RE_HUD_DAMAGE) && !retail_hidden(AT_RE_HUD_TIMER));
        // hide-hud implies hide-names; the pause panel (8) and the gallery (9..11) are never masked
        set(false, true);
        assert!((0..8).all(retail_hidden));
        assert!((8..12).all(|i| !retail_hidden(i)));
        set(false, false);
    }
}
