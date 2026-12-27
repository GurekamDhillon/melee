//! port: the Nucleus page's search (Z on the list), on Melee's name-entry keyboard (name_keyboard.rs). No name tag is
//! made, and the Names screen behind the keyboard is never on screen: its object goes as soon as the keyboard is up.
#![allow(static_mut_refs, clippy::missing_safety_doc)]

use super::menu_parts::{gobj_free, text_alive, texts_free};
use super::mnevent::ext::HSD_GObjFree;
use super::mnmain::{line_sis, mn_804A04F0, mn_804D6BC8};
use super::mnnucleus::{reopen, LAST};
use super::name_keyboard::{self, Press, Typist};
use super::nucleus_page::PageQuery;
use core::ffi::c_void;
use core::ptr::null_mut;
use melee_runtime::tu::gobj_native::HSD_GObj_CurrentInvokedProcGObj;
use melee_types::*;

pub const SEARCH_MAX: usize = 24;
/// The keys that confirm.
const CONFIRM_KEYS: [i32; 2] = [0x38, 0x39];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Char(char),
    Space,
    Erase,
}

/// False: refused.
fn type_key(text: &mut String, k: Key) -> bool {
    let c = match k {
        Key::Erase => return text.pop().is_some(),
        Key::Space => ' ',
        Key::Char(c) => c,
    };
    // no space in front, and no two together
    let fits = text.len() < SEARCH_MAX && (c != ' ' || !text.is_empty() && !text.ends_with(' '));
    if fits {
        text.push(c);
    }
    fits
}

/// What a key of the keyboard types, by its glyph; None: nothing the search can use. A blank key is a space, as in a
/// name tag.
fn glyph_key(glyph: &[u8]) -> Option<Key> {
    match *glyph {
        [0x81, 0x40, ..] => Some(Key::Space),
        [0x81, 0x7C, ..] => Some(Key::Char('-')),
        [0x81, 0x44, ..] => Some(Key::Char('.')),
        _ => super::slippi_online::glyph_to_code_char(glyph).map(|c| Key::Char(c as char)),
    }
}

/// The typed text as the engine is asked for it.
fn searched(text: &str) -> String {
    text.trim().to_ascii_lowercase()
}

/// A search as the keyboard shows it.
fn typed(text: &str) -> String {
    text.chars().filter(char::is_ascii).take(SEARCH_MAX).collect::<String>().to_ascii_uppercase()
}

/// What is being typed.
struct Entry {
    text: String,
    left: Option<Left>,
}
/// The keyboard is left: its texts, and the frames since.
struct Left {
    texts: [*mut HSD_Text; 3],
    frames: u32,
    /// How far right of the side keys their outline stands.
    outline: f32,
}

static mut ENTRY: Option<Entry> = None;
/// The keyboard's object, until the engine destroys it.
static mut KEYBOARD: *mut HSD_GObj = null_mut();

static TYPIST: Typist = Typist {
    key: |glyph| {
        let (Some(e), Some(k)) = (unsafe { ENTRY.as_mut() }, glyph_key(glyph)) else { return Press::Refused };
        match type_key(&mut e.text, k) {
            false => Press::Refused,
            true if e.text.len() == SEARCH_MAX => Press::Full,
            true => Press::Taken,
        }
    },
    erase: || unsafe { ENTRY.as_mut() }.is_some_and(|e| type_key(&mut e.text, Key::Erase)),
    clear: || if let Some(e) = unsafe { ENTRY.as_mut() } { e.text.clear() },
    text: || unsafe { ENTRY.as_ref() }.map_or(&[], |e| e.text.as_bytes()),
    ready: || true,
    leave: left,
    field: 12,
    pitch: 0.3,
    font: Vec2 { x: 0.022, y: 0.044 },
};

/// The search has the keyboard.
pub unsafe fn active() -> bool {
    ENTRY.as_ref().is_some_and(|e| e.left.is_none())
}
/// Its words for a key; None: the disc's. There is no list of names behind BACK, as the disc's own have it.
pub unsafe fn line(key: i32) -> Option<&'static [u8]> {
    match key {
        _ if !active() => None,
        0x32 => Some(b"Go back."),
        _ => CONFIRM_KEYS.contains(&key).then_some(b"Search for this."),
    }
}

unsafe extern "C" fn keyboard_gone(data: *mut c_void) {
    KEYBOARD = null_mut();
    super::mnnamenew::ext::HSD_Free(data);
}

/// The caller frees its own think object. The rest of the question comes back as it is.
pub unsafe fn open(q: &PageQuery) {
    let text = typed(&q.text);
    finish_now();
    mn_804D6BC8.cooldown = 5;
    mn_804A04F0.entering_menu = 1;
    eprintln!("keyboard: open, text {text:?}");
    ENTRY = Some(Entry { text, left: None });
    name_keyboard::begin(&TYPIST);
    name_keyboard::from_names();
    HSD_GObjFree(super::mnname::mnName_804D6BF8);
    KEYBOARD = super::mnnamenew::mnNameNew_804D6C08;
    (*KEYBOARD).user_data_remove_func = Some(keyboard_gone);
    let data = (*KEYBOARD).user_data as *mut NameNewEntry;
    if (*data).mode != 2 {
        // a Japanese save opens on kana, which the search cannot use
        super::mnnamenew::mnNameNew_KeySetup(data, 2);
        super::mnnamenew::mnNameNew_8023B0F8(KEYBOARD, (*data).x1);
        super::mnnamenew::mnNameNew_8023B314(data, (*data).x1 as i32);
    }
    name_keyboard::show(data);
}

/// The keyboard has set its description line for `key`.
pub unsafe fn describe(text: *mut HSD_Text, key: i32) {
    static mut LINE: [u8; 256] = [0; 256];
    if let Some(l) = line(key) {
        (*text).sis_buffer = line_sis((*text).sis_buffer, l, &raw mut LINE as *mut u8);
    }
}

/// Joints of the keyboard: the outline round the side keys, and those keys.
const OUTLINE: usize = 1;
const SIDE_KEYS: usize = 6;
unsafe fn joint_x(data: *mut NameNewEntry, n: usize) -> f32 {
    (*((*data).jobjs[n] as *mut HSD_JObj)).translate.x
}

unsafe fn leaving(data: *mut NameNewEntry) {
    if let Some(e) = ENTRY.as_mut() {
        e.left = Some(Left { texts: [(*data).key_text, (*data).name_disp_text, (*data).desc_text], frames: 0, outline: joint_x(data, OUTLINE) - joint_x(data, SIDE_KEYS) });
    }
}

/// The question the search goes back with: the old one, unless it was confirmed.
fn answer(q: PageQuery, text: Option<String>) -> PageQuery {
    PageQuery { text: text.map_or(q.text, |t| searched(&t)), ..q }
}

unsafe fn left(confirmed: bool) {
    let Some(e) = ENTRY.as_ref() else { return };
    let text = confirmed.then(|| e.text.clone());
    leaving((*KEYBOARD).user_data as *mut NameNewEntry);
    eprintln!("keyboard: done, text {text:?}");
    mn_804A04F0.x10 = 0; // the keyboard starts its exit
    reopen(answer(LAST.clone().unwrap_or_default(), text), 0x14);
    HSD_GObjFree(HSD_GObj_CurrentInvokedProcGObj);
}

/// The field's cursor stands on one of the four name slots; ours follows the text.
pub unsafe fn caret(keyboard: *mut HSD_GObj) {
    let Some(e) = ENTRY.as_ref().filter(|_| active()) else { return };
    let data = (*keyboard).user_data as *mut NameNewEntry;
    let slot = |i: usize| (*((*data).jobjs[14 + i] as *mut HSD_JObj)).translate.x;
    let j = (*data).jobjs[13] as *mut HSD_JObj;
    let at = e.text.len().min(TYPIST.field) as f32 + 0.3;
    super::hsd::HSD_JObjSetTranslateX(j, slot(0) + (slot(1) - slot(0)) * TYPIST.pitch * at);
    super::hsd::HSD_JObjSetScaleX(j, TYPIST.pitch * 4.0 / 3.0);
}

/// Once a frame from the menu scene: report when the keyboard is gone.
pub unsafe fn tick() {
    let Some(l) = ENTRY.as_mut().and_then(|e| e.left.as_mut()) else { return };
    l.frames += 1;
    if !KEYBOARD.is_null() {
        // the outline has no exit of its own: it stood there empty until the keyboard was gone
        let data = (*KEYBOARD).user_data as *mut NameNewEntry;
        super::hsd::HSD_JObjSetTranslateX((*data).jobjs[OUTLINE] as *mut HSD_JObj, joint_x(data, SIDE_KEYS) + l.outline);
    }
    if KEYBOARD.is_null() || l.frames > 60 {
        let texts = l.texts.iter().filter(|&&t| !t.is_null() && text_alive(t)).count();
        eprintln!("keyboard: closed, gobjs {}, texts {texts}", !KEYBOARD.is_null() as u32);
        ENTRY = None;
    }
}

/// The scene is ending under the keyboard, or the page is opened again: free everything now.
pub unsafe fn finish_now() {
    if ENTRY.is_none() {
        return;
    }
    if active() {
        name_keyboard::off();
        if !KEYBOARD.is_null() {
            let data = (*KEYBOARD).user_data as *mut NameNewEntry;
            leaving(data);
            texts_free(&[(*data).key_text, (*data).name_disp_text, (*data).desc_text]);
            ((*data).key_text, (*data).name_disp_text, (*data).desc_text) = (null_mut(), null_mut(), null_mut());
        }
    }
    gobj_free(KEYBOARD);
    KEYBOARD = null_mut();
    tick();
    ENTRY = None;
}

#[cfg(test)]
mod tests {
    use super::super::menu_rows::tests::{heard, HEARD};
    use super::*;
    use std::vec::Vec;

    #[test]
    fn typing() {
        let mut t = String::new();
        assert!(!type_key(&mut t, Key::Erase));
        assert!(!type_key(&mut t, Key::Space)); // leading
        for _ in 0..SEARCH_MAX {
            assert!(type_key(&mut t, Key::Char('A')));
        }
        assert!(!type_key(&mut t, Key::Char('A')) && !type_key(&mut t, Key::Space));
        assert_eq!(t.len(), 24);
        assert!(type_key(&mut t, Key::Erase));
        assert!(type_key(&mut t, Key::Space));
        assert!(type_key(&mut t, Key::Erase) && type_key(&mut t, Key::Erase));
        assert!(type_key(&mut t, Key::Space));
        assert!(!type_key(&mut t, Key::Space)); // doubled
        assert!(type_key(&mut t, Key::Char('9')));
        assert_eq!(t, format!("{} 9", "A".repeat(22)));
    }

    /// The US keyboard's keys: what the search has no use for is refused.
    #[test]
    fn keys() {
        let typed: String = (0..50)
            .filter_map(|n| {
                let mut g = [0u8; 8];
                unsafe { super::super::mnnamenew::AddCharacterToName(g.as_mut_ptr().cast(), n, 0, 2) };
                glyph_key(&g)
            })
            .map(|k| if let Key::Char(c) = k { c } else { ' ' })
            .collect();
        for c in ('A'..='Z').chain('0'..='9').chain("-. ".chars()) {
            assert!(typed.contains(c), "{c:?} in {typed:?}");
        }
        for s in [&b"\x81\x49"[..], b"\x81\x90", b"\x82\xA0", b"\x83\x41", b"\0", b""] {
            assert_eq!(glyph_key(s), None, "{s:x?}");
        }
    }

    /// The engine searches in lower case; the keyboard shows capitals. A space left at the end is not searched.
    #[test]
    fn the_text_goes_out_and_comes_back() {
        assert_eq!(searched("NEON FOX "), "neon fox");
        assert_eq!(searched(""), "");
        assert_eq!(typed("neon fox"), "NEON FOX");
        assert_eq!(typed(&"x".repeat(40)).len(), SEARCH_MAX);
    }

    /// What the real keyboard types in a search that holds `text`: the text after, the sounds, whether it was left and how,
    /// and where the cursor is.
    fn real_keys(text: &str, keys: &[u32]) -> (String, Vec<i32>, Option<bool>, u16) {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        static mut LEFT: Option<bool> = None;
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            super::super::mnmain::ext::H_lbAudioAx_80024030 = Some(heard);
            LEFT = None;
            ENTRY = Some(Entry { text: text.into(), left: None });
            let who = Typist { leave: |confirmed| LEFT = Some(confirmed), ..TYPIST };
            let mut cursor = 0;
            name_keyboard::keys(keys);
            assert_eq!(name_keyboard::typed(&who, &mut cursor), LEFT.is_none());
            let now = ENTRY.as_ref().unwrap().text.clone();
            // what came after leaving is not kept
            assert!(name_keyboard::typed(&who, &mut cursor));
            assert_eq!(ENTRY.take().unwrap().text, now);
            (now, HEARD.take(), LEFT, cursor)
        }
    }
    const ENTER: u32 = 1 << 24 | 1;
    const ESCAPE: u32 = 1 << 24 | 2;
    const BACKSPACE: u32 = 1 << 24 | 3;
    fn chars(s: &str) -> Vec<u32> {
        s.chars().map(|c| 3 << 24 | c as u32).collect()
    }

    #[test]
    fn typed_keys_type() {
        assert_eq!(real_keys("", &chars("fOx 2-")), ("FOX 2-".into(), vec![1; 6], None, 0));
        assert_eq!(real_keys("FOX", &[BACKSPACE, 2 << 24 | 3]), ("FO".into(), vec![0], None, 0));
        assert_eq!(real_keys("", &[BACKSPACE]), ("".into(), vec![], None, 0));
    }

    #[test]
    fn other_letters_are_ignored() {
        assert_eq!(real_keys("FOX", &chars("\u{e9}\u{416}/#\u{7}")), ("FOX".into(), vec![], None, 0));
    }

    #[test]
    fn the_25th_letter_is_refused() {
        let full = "A".repeat(SEARCH_MAX);
        assert_eq!(real_keys(&full[1..], &chars("ab")), (full, vec![1, 3], None, 0x39));
    }

    #[test]
    fn enter_and_escape() {
        let then_more = |k: u32| [chars("x"), vec![k], chars("yz")].concat();
        assert_eq!(real_keys("FO", &then_more(ENTER)), ("FOX".into(), vec![1, 1], Some(true), 0));
        assert_eq!(real_keys("FO", &then_more(ESCAPE)), ("FOX".into(), vec![1, 0], Some(false), 0));
        let old = PageQuery { text: "old".into(), ..Default::default() };
        assert_eq!((answer(old.clone(), Some("FOX ".into())).text, answer(old, None).text), ("fox".into(), "old".into()));
    }
}
