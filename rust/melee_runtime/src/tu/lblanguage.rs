//! src/melee/lb/lblanguage.c: the game language setting (`gmMainLib_804D3EE0->language`) and the
//! saved language in the game prefs. Checked bit for bit against the C by a state oracle
//! (tests/tu_lblanguage.rs over gen/turef/tu_lblanguage_ref.c).
#![allow(non_snake_case, non_upper_case_globals, dead_code, static_mut_refs)]

use melee_types::*;

/// `enum { LANG_JP, LANG_US, LANG_COUNT }` (lb/lblanguage.h).
pub const LANG_JP: enum_t = 0;
pub const LANG_US: enum_t = 1;
pub const LANG_COUNT: enum_t = 2;

/// Callees and globals of other TUs (gm/gmmain_lib.c). Each is a settable hook; unset it panics.
pub mod ext {
    use super::*;
    use crate::tu::lbext::lb_hook;
    // BEGIN GENERATED ext

    // END GENERATED ext
    // The global `struct gmm_x0* gmMainLib_804D3EE0` (gm/gmmain_lib.c), read through a hook.
    lb_hook!(H_gmMainLib_804D3EE0, gmMainLib_804D3EE0, () -> *mut gmm_x0);
    lb_hook!(H_gmMainLib_GetGamePrefs, gmMainLib_GetGamePrefs, () -> *mut GamePrefs);
}

/// `lbLang_GetLanguageSetting`.
pub fn lbLang_GetLanguageSetting() -> enum_t {
    melee_core::ct!("lbLang_GetLanguageSetting");
    melee_core::referee_native!(lbLang_GetLanguageSetting, [], i, lbLang_GetLanguageSetting()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { (*ext::gmMainLib_804D3EE0()).language as enum_t }
}

/// `lbLang_SetLanguageSetting`: stores `language` when it is a valid language; returns it as given.
pub fn lbLang_SetLanguageSetting(language: enum_t) -> enum_t {
    melee_core::ct!("lbLang_SetLanguageSetting");
    melee_core::referee_native!(lbLang_SetLanguageSetting, [I(language)], i, lbLang_SetLanguageSetting(language)); // referee: entry hook (gen_entry_hooks.py)
    if language >= 0 && language < LANG_COUNT {
        unsafe { (*ext::gmMainLib_804D3EE0()).language = language as u8 };
    }
    language
}

/// `lbLang_IsSettingJP`.
pub fn lbLang_IsSettingJP() -> bool {
    melee_core::ct!("lbLang_IsSettingJP");
    melee_core::referee_native!(lbLang_IsSettingJP, [], i, lbLang_IsSettingJP()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { (*ext::gmMainLib_804D3EE0()).language as enum_t == LANG_JP }
}

/// `lbLang_IsSettingUS`.
pub fn lbLang_IsSettingUS() -> bool {
    melee_core::ct!("lbLang_IsSettingUS");
    melee_core::referee_native!(lbLang_IsSettingUS, [], i, lbLang_IsSettingUS()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { (*ext::gmMainLib_804D3EE0()).language as enum_t == LANG_US }
}

/// `lbLang_GetSavedLanguage`.
pub fn lbLang_GetSavedLanguage() -> enum_t {
    melee_core::ct!("lbLang_GetSavedLanguage");
    melee_core::referee_native!(lbLang_GetSavedLanguage, [], i, lbLang_GetSavedLanguage()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { (*ext::gmMainLib_GetGamePrefs()).saved_language as enum_t }
}

/// `lbLang_SetSavedLanguage`.
pub fn lbLang_SetSavedLanguage(language: enum_t) {
    melee_core::ct!("lbLang_SetSavedLanguage");
    melee_core::referee_native!(lbLang_SetSavedLanguage, [I(language)], v, lbLang_SetSavedLanguage(language)); // referee: entry hook (gen_entry_hooks.py)
    if language >= 0 && language < LANG_COUNT {
        unsafe { (*ext::gmMainLib_GetGamePrefs()).saved_language = language as u8 };
    }
}

/// `lbLang_IsSavedLanguageJP`.
pub fn lbLang_IsSavedLanguageJP() -> bool {
    melee_core::ct!("lbLang_IsSavedLanguageJP");
    melee_core::referee_native!(lbLang_IsSavedLanguageJP, [], i, lbLang_IsSavedLanguageJP()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { (*ext::gmMainLib_GetGamePrefs()).saved_language as enum_t == LANG_JP }
}

/// `lbLang_IsSavedLanguageUS`.
pub fn lbLang_IsSavedLanguageUS() -> bool {
    melee_core::ct!("lbLang_IsSavedLanguageUS");
    melee_core::referee_native!(lbLang_IsSavedLanguageUS, [], i, lbLang_IsSavedLanguageUS()); // referee: entry hook (gen_entry_hooks.py)
    unsafe { (*ext::gmMainLib_GetGamePrefs()).saved_language as enum_t == LANG_US }
}
