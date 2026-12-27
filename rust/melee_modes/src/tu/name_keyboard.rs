//! port: Melee's name-entry keyboard for text that is not a name tag: Slippi Direct's connect code (slippi_online.rs)
//! and the Nucleus page's search (mnnucleus_search.rs). The keyboard is reached the way the Names screen's "New" reaches
//! it: the vanilla keys, cursor and sounds; only the input routine is ours while a user of this module has it, and no
//! name tag is made. Start (or the OK key) confirms, B erases (leaves when empty), X clears, BACK leaves.
//! The search also takes a real keyboard ([`keys`]); the connect code does not, whose player may have A on it.
#![allow(static_mut_refs, clippy::missing_safety_doc)]

use super::mnmain::ext::{lbAudioAx_80024030, HSD_SisLib_803A5CC4};
use super::mnmain::{mn_804A04F0, mn_80229624};
use super::mnnamenew::*;
use core::sync::atomic::{AtomicI32, Ordering};
use melee_runtime::tu::hsd_3A64 as sis;
use melee_types::*;

pub enum Press {
    Refused,
    Taken,
    /// Taken, and nothing more fits: the cursor goes to the OK key.
    Full,
}

/// Who types, and what a key does to their text. The sounds are played here.
pub struct Typist {
    /// A key's glyph (fullwidth Shift-JIS, zero ended).
    pub key: unsafe fn(&[u8]) -> Press,
    /// False when there was nothing to erase.
    pub erase: unsafe fn() -> bool,
    pub clear: unsafe fn(),
    /// The text as it stands, printable ASCII.
    pub text: unsafe fn() -> &'static [u8],
    /// Whether it can be confirmed.
    pub ready: unsafe fn() -> bool,
    /// The keyboard was left; true: confirmed.
    pub leave: unsafe fn(bool),
    /// How many characters the name field shows (the last ones), their pitch in name slots, and their size.
    pub field: usize,
    pub pitch: f32,
    pub font: Vec2,
}

/// 0: off, 1: the Names screen is opening and the keyboard follows on its first frame, 2: the keyboard takes input.
static STATE: AtomicI32 = AtomicI32::new(0);
static mut WHO: Option<&'static Typist> = None;
/// The real keyboard's keys (`PadSystem::ui_keys`) since the last input, and how many.
static mut TYPED: ([u32; 64], usize) = ([0; 64], 0);

pub fn pending() -> bool {
    STATE.load(Ordering::Relaxed) == 1
}
pub fn active() -> bool {
    STATE.load(Ordering::Relaxed) == 2
}

/// The Names screen opens, then the keyboard for `who`.
pub unsafe fn begin(who: &'static Typist) {
    WHO = Some(who);
    TYPED.1 = 0;
    STATE.store(1, Ordering::Relaxed);
    super::mnname::mnName_8023AC40();
}

/// The keyboard has no user any more.
pub fn off() {
    STATE.store(0, Ordering::Relaxed);
}

/// Press the open Names screen's "New" (the vanilla path).
pub unsafe fn from_names() {
    use super::mnname::*;
    let gobj2 = (*mnName_804D6BF8).user_data as *mut MnName_GObj;
    mnName_80239878(1, gobj2 as *mut HSD_GObj);
    mnName_80238A04(gobj2 as *mut HSD_GObj, 0x18, 1);
    if !(*gobj2).text2.is_null() {
        HSD_SisLib_803A5CC4((*gobj2).text2);
    }
    let count = mnName_CountValid();
    mnNameNew_EnterFromMnName(count as s32 as *mut core::ffi::c_void);
    STATE.store(2, Ordering::Relaxed);
}

pub(super) unsafe fn show(data: *mut NameNewEntry) {
    let Some(who) = WHO else { return };
    let code = (who.text)();
    // the field's four slots keep the vanilla cursor; the whole text is drawn by `draw` (mnNameNew_8023CE4C)
    let shown = &code[code.len().saturating_sub(4)..];
    let text = &raw mut mnNameNew_CurrentNameText as *mut u8;
    for slot in 0..4 {
        let p = text.add(slot * 3);
        match shown.get(slot) {
            Some(&c) => core::ptr::copy_nonoverlapping(glyph(c).as_ptr(), p, 3),
            None => *p = mnNameNew_NullCharacter[0] as u8,
        }
    }
    (*data).cursor_pos = shown.len().min(3) as u8;
    mnNameNew_8023CE4C();
}

/// The fullwidth Shift-JIS form, as the keyboard types it, zero ended.
fn glyph(c: u8) -> [u8; 3] {
    let [hi, lo] = match c {
        b' ' => 0x8140,
        _ if c.is_ascii_alphanumeric() => 0x8200 | (c.to_ascii_uppercase() + 0x1F) as u16,
        _ => super::slippi_chat::sjis_punct(c).unwrap_or(0x8140),
    }
    .to_be_bytes();
    [hi, lo, 0]
}

/// The fullwidth form for the text draw, which takes UTF-8 (U+FF03 '#', U+FF10.. digits, U+FF21.. letters, U+3000 space).
fn fullwidth(c: u8) -> char {
    if c == b' ' { '\u{3000}' } else { char::from_u32(0xFF00 + (c as u32 - 0x20)).unwrap() }
}

/// The name field while the keyboard has a user: every character that fits, not just the last four. Returns false when
/// it has none (the vanilla draw runs).
pub unsafe fn draw(text: *mut HSD_Text, slot_pitch: f32) -> bool {
    let Some(who) = WHO.filter(|_| active()) else { return false };
    (*text).font_size = who.font;
    let pitch = slot_pitch * who.pitch;
    let all = (who.text)();
    for (i, &c) in all[all.len().saturating_sub(who.field)..].iter().enumerate() {
        let mut b = [0u8; 4];
        let n = sis::HSD_SisLib_803A6B98(text, pitch * i as f32 / (*text).font_size.x, 0.0, Some(fullwidth(c).encode_utf8(&mut b)));
        let col = mnNameNew_804D4F78;
        sis::HSD_SisLib_803A74F0(text, n, &col);
    }
    true
}

unsafe fn leave(who: &Typist, confirmed: bool) {
    off();
    (who.leave)(confirmed);
}

unsafe fn confirm(who: &Typist) -> bool {
    let ok = (who.ready)();
    lbAudioAx_80024030(if ok { 1 } else { 3 });
    if ok {
        leave(who, true);
    }
    ok
}

/// A glyph goes to the text; `hov`: the cursor.
unsafe fn press(who: &Typist, glyph: &[u8], hov: *mut u16) {
    match (who.key)(glyph) {
        Press::Refused => lbAudioAx_80024030(3),
        p => {
            lbAudioAx_80024030(1);
            if let Press::Full = p {
                *hov = 0x39;
            }
        }
    }
}

/// Keys of the real keyboard, held until the keyboard's next input. More than a tick can hold are dropped.
pub fn keys(k: &[u32]) {
    unsafe {
        let (held, n) = &mut *(&raw mut TYPED);
        for (to, from) in held[*n..].iter_mut().zip(k) {
            *to = *from;
            *n += 1;
        }
    }
}

/// What [`keys`] holds, as if pressed on the screen's keys. What those can't type is ignored. False: the keyboard was left.
pub(super) unsafe fn typed(who: &Typist, hov: *mut u16) -> bool {
    let (held, n) = core::mem::replace(&mut *(&raw mut TYPED), ([0; 64], 0));
    for &k in &held[..n] {
        match (k >> 24, char::from_u32(k & 0xFF_FFFF)) {
            (1, Some('\u{1}')) => {
                if confirm(who) {
                    return false;
                }
            }
            (1, Some('\u{2}')) => {
                lbAudioAx_80024030(0);
                leave(who, false);
                return false;
            }
            // a held key goes on erasing, so nothing left to erase makes no sound
            (1, Some('\u{3}')) => {
                if (who.erase)() {
                    lbAudioAx_80024030(0);
                }
            }
            (3, Some(c)) if c.is_ascii_alphanumeric() || " -.".contains(c) => {
                press(who, &glyph(c as u8), hov);
            }
            _ => {}
        }
    }
    true
}

/// The keyboard's input (Hero `kb_input`).
pub unsafe fn input() {
    let Some(who) = WHO else { return };
    let data = (*mnNameNew_804D6C08).user_data as *mut NameNewEntry;
    let hov = &raw mut mn_804A04F0.hovered_selection;
    if !typed(who, hov) {
        return;
    }
    let b = mn_80229624(mnNameNew_PortInUse as u32);
    mn_804A04F0.buttons = b as u64;
    if b & MenuInput_AButton as u32 != 0 {
        let sel = *hov;
        if sel < 0x32 {
            let mut g = [0 as core::ffi::c_char; 8];
            AddCharacterToName(g.as_mut_ptr(), sel as u8, 0, (*data).mode);
            let g: [u8; 8] = core::mem::transmute(g);
            press(who, &g, hov);
        } else if sel == 0x36 {
            lbAudioAx_80024030(if (who.erase)() { 0 } else { 3 });
        } else if sel == 0x38 || sel == 0x39 {
            if confirm(who) {
                return;
            }
        } else if sel == 0x32 {
            lbAudioAx_80024030(0);
            return leave(who, false);
        } else {
            lbAudioAx_80024030(3);
        }
    } else if b & MenuInput_StartButton as u32 != 0 {
        if confirm(who) {
            return;
        }
    } else if b & MenuInput_Back as u32 != 0 {
        lbAudioAx_80024030(0);
        if !(who.erase)() {
            return leave(who, false);
        }
    } else if b & MenuInput_XButton as u32 != 0 {
        (who.clear)();
        lbAudioAx_80024030(0);
    } else if b & (MenuInput_Up | MenuInput_Down | MenuInput_Left | MenuInput_Right) as u32 != 0 {
        let next = mnNameNew_8023BAA8(data, b as i32, *hov as u8) as u16;
        if next != *hov {
            lbAudioAx_80024030(2);
            mnNameNew_8023B0F8(mnNameNew_804D6C08, next as u8);
            *hov = next;
            if next < 0x32 {
                (*data).last_key_sel = next as u8;
            }
            mnNameNew_8023B314(data, next as i32);
        }
    }
    show(data);
}
