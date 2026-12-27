//! port: Melee's name-entry keyboard (name_keyboard.rs) for a page of ours: the Nucleus page's search (Z on the list), and
//! the addresses of mndirect.rs. No name tag is made, and the Names screen behind the keyboard is never on screen: its object
//! goes as soon as the keyboard is up.
#![allow(static_mut_refs, clippy::missing_safety_doc)]

use super::menu_parts::{gobj_free, text_alive, texts_free};
use super::mnevent::ext::HSD_GObjFree;
use super::mnmain::{line_sis, mn_804A04F0, mn_804D6BC8};
use super::menu_rows::NUCLEUS_SEL;
use super::mnnucleus::{reopen, LAST};
use super::name_keyboard::{self, Press, Typist};
use super::nucleus_page::PageQuery;
use core::ffi::c_void;
use core::ptr::null_mut;
use melee_runtime::tu::gobj_native::HSD_GObj_CurrentInvokedProcGObj;
use melee_types::*;

/// What a page wants typed. Letters, digits, `-` and `.` always are.
pub struct Typing {
    pub blank: char, // what the empty keys type: ' ' or ':'
    pub max: usize,
    pub light: i32,                             // the main menu row the page is behind
    pub line: fn(i32) -> Option<&'static [u8]>, // our words in the bar for a key; None: the disc's
    pub done: unsafe fn(Option<String>),        // the text; None: the keyboard was left
    pub who: Typist,                            // TYPIST, with the size of the page's text
}

pub const SEARCH_MAX: usize = 24;
/// The keys that confirm.
pub const CONFIRM_KEYS: [i32; 2] = [0x38, 0x39];

static SEARCH: Typing = Typing {
    blank: ' ',
    max: SEARCH_MAX,
    light: NUCLEUS_SEL,
    line: |key| CONFIRM_KEYS.contains(&key).then_some(b"Search for this."),
    done: |text| unsafe { reopen(answer(LAST.clone().unwrap_or_default(), text), 0x14) },
    who: TYPIST,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Char(char),
    Space,
    Erase,
}

/// False: refused.
fn type_key(t: &Typing, text: &mut String, k: Key) -> bool {
    let c = match k {
        Key::Erase => return text.pop().is_some(),
        Key::Space => t.blank,
        Key::Char(c) => c,
    };
    // an address has no space, a search none in front and no two together
    let fits = text.len() < t.max && (c != ' ' || t.blank == ' ' && !text.is_empty() && !text.ends_with(' '));
    if fits {
        text.push(c);
    }
    fits
}

/// What a key types, by its glyph: the screen's are full width, a real keyboard's not. None: nothing a page can use. A
/// blank key is a space, as in a name tag, or what [`Typing::blank`] says.
fn glyph_key(glyph: &[u8]) -> Option<Key> {
    let c = core::str::from_utf8(glyph.split(|&b| b == 0).next()?).ok()?.chars().next()?;
    match c {
        '\u{3000}' => Some(Key::Space),
        '\u{ff0d}' => Some(Key::Char('-')),
        '\u{ff0e}' => Some(Key::Char('.')),
        _ if c.is_ascii_alphanumeric() || " -.:".contains(c) => Some(Key::Char(c.to_ascii_uppercase())),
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
    t: &'static Typing,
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

pub const TYPIST: Typist = Typist {
    key: |glyph| {
        let (Some(e), Some(k)) = (unsafe { ENTRY.as_mut() }, glyph_key(glyph)) else { return Press::Refused };
        match type_key(e.t, &mut e.text, k) {
            false => Press::Refused,
            true if e.text.len() == e.t.max => Press::Full,
            true => Press::Taken,
        }
    },
    // a search does without the letters it has no use for; an address would be another one, so it refuses them aloud
    hears: |c| unsafe { ENTRY.as_ref() }.is_some_and(|e| e.t.blank != ' ' || c.is_ascii_alphanumeric() || " -.".contains(c)),
    erase: || unsafe { ENTRY.as_mut() }.is_some_and(|e| type_key(e.t, &mut e.text, Key::Erase)),
    clear: || if let Some(e) = unsafe { ENTRY.as_mut() } { e.text.clear() },
    text: || unsafe { ENTRY.as_ref() }.map_or(&[], |e| e.text.as_bytes()),
    ready: || true,
    leave: left,
    field: 12,
    pitch: 0.3,
    font: Vec2 { x: 0.022, y: 0.044 },
};

/// The page that has the keyboard.
unsafe fn typing() -> Option<&'static Typing> {
    ENTRY.as_ref().filter(|e| e.left.is_none()).map(|e| e.t)
}
pub unsafe fn active() -> bool {
    typing().is_some()
}
pub unsafe fn light() -> Option<i32> {
    typing().map(|t| t.light)
}
/// Its words for a key. There is no list of names behind BACK, as the disc's own have it.
pub unsafe fn line(key: i32) -> Option<&'static [u8]> {
    let t = typing()?;
    if key == 0x32 { Some(b"Go back.") } else { (t.line)(key) }
}

unsafe extern "C" fn keyboard_gone(data: *mut c_void) {
    KEYBOARD = null_mut();
    super::mnnamenew::ext::HSD_Free(data);
}

/// The Nucleus page's search. The rest of the question comes back as it is.
pub unsafe fn open(q: &PageQuery) {
    type_for(&SEARCH, &typed(&q.text));
}

/// The keyboard opens with `text` in it. The caller frees its own think object.
pub unsafe fn type_for(t: &'static Typing, text: &str) {
    finish_now();
    mn_804D6BC8.cooldown = 5;
    mn_804A04F0.entering_menu = 1;
    ENTRY = Some(Entry { t, text: text.into(), left: None });
    name_keyboard::begin(&t.who);
    name_keyboard::from_names();
    HSD_GObjFree(super::mnname::mnName_804D6BF8);
    KEYBOARD = super::mnnamenew::mnNameNew_804D6C08;
    (*KEYBOARD).user_data_remove_func = Some(keyboard_gone);
    let data = (*KEYBOARD).user_data as *mut NameNewEntry;
    if (*data).mode != 2 {
        // a Japanese save opens on kana, which no page can use
        super::mnnamenew::mnNameNew_KeySetup(data, 2);
        super::mnnamenew::mnNameNew_8023B0F8(KEYBOARD, (*data).x1);
        super::mnnamenew::mnNameNew_8023B314(data, (*data).x1 as i32);
    }
    name_keyboard::show(data);
    eprintln!("keyboard: open, text {text:?}");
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
    let (done, text) = (e.t.done, confirmed.then(|| e.text.clone()));
    leaving((*KEYBOARD).user_data as *mut NameNewEntry);
    eprintln!("keyboard: done, text {text:?}");
    mn_804A04F0.x10 = 0; // the keyboard starts its exit
    done(text);
    HSD_GObjFree(HSD_GObj_CurrentInvokedProcGObj);
}

/// The field's cursor stands on one of the four name slots; ours follows the text.
pub unsafe fn caret(keyboard: *mut HSD_GObj) {
    let Some(e) = ENTRY.as_ref().filter(|_| active()) else { return };
    let data = (*keyboard).user_data as *mut NameNewEntry;
    let slot = |i: usize| (*((*data).jobjs[14 + i] as *mut HSD_JObj)).translate.x;
    let (j, who) = ((*data).jobjs[13] as *mut HSD_JObj, &e.t.who);
    let at = e.text.len().min(who.field) as f32 + 0.3;
    super::hsd::HSD_JObjSetTranslateX(j, slot(0) + (slot(1) - slot(0)) * who.pitch * at);
    super::hsd::HSD_JObjSetScaleX(j, who.pitch * 4.0 / 3.0);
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
pub(super) mod tests {
    use super::super::{menu_rows::tests::{heard, HEARD}, mndirect, mnnamenew::AddCharacterToName};
    use super::*;
    use std::vec::Vec;

    fn type_key(text: &mut String, k: Key) -> bool {
        super::type_key(&SEARCH, text, k)
    }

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
        let key = |s: &str| glyph_key(s.as_bytes());
        assert_eq!(key("\u{ff21}\0"), Some(Key::Char('A')));
        assert_eq!(key("\u{ff19}"), Some(Key::Char('9')));
        assert_eq!((key("\u{ff0d}"), key("\u{ff0e}")), (Some(Key::Char('-')), Some(Key::Char('.'))));
        assert_eq!(key("\u{3000}"), Some(Key::Space));
        for s in ["\u{ff01}", "\u{ff1f}", "\u{ff06}", "\u{ff04}", "\u{ff20}", "\u{ff1d}", "\u{ff0b}", "\u{ff05}", "\u{3042}", "\u{30a2}", "\0", ""] {
            assert_eq!(key(s), None, "{s:?}");
        }
    }

    #[test]
    fn the_empty_key_is_a_colon_here_and_a_space_there() {
        for key in 0..0x32 {
            let mut glyph = [0; 8];
            unsafe { AddCharacterToName(glyph.as_mut_ptr(), key, 0, 2) };
            let empty = glyph_key(&glyph.map(|b| b as u8)) == Some(Key::Space);
            assert_eq!((mndirect::KEYS.line)(key as i32), empty.then_some(&b"Types a colon."[..]), "{key:#x}");
            assert_eq!((SEARCH.line)(key as i32), None);
        }
        let typed = |t| {
            let mut text = "A".into();
            assert!(super::type_key(t, &mut text, Key::Space));
            text
        };
        assert_eq!((typed(&mndirect::KEYS), typed(&SEARCH)), ("A:".into(), "A ".into()));
    }

    /// The engine searches in lower case; the keyboard shows capitals. A space left at the end is not searched.
    #[test]
    fn the_text_goes_out_and_comes_back() {
        assert_eq!(searched("NEON FOX "), "neon fox");
        assert_eq!(searched(""), "");
        assert_eq!(typed("neon fox"), "NEON FOX");
        assert_eq!(typed(&"x".repeat(40)).len(), SEARCH_MAX);
    }

    fn real_keys(text: &str, keys: &[u32]) -> (String, Vec<i32>, Option<bool>, u16) {
        real_keys_for(&SEARCH, text, keys)
    }

    /// What the real keyboard types for a page that has `text`: the text after, the sounds, whether it was left and how,
    /// and where the cursor is.
    pub fn real_keys_for(t: &'static Typing, text: &str, keys: &[u32]) -> (String, Vec<i32>, Option<bool>, u16) {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        static mut LEFT: Option<bool> = None;
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            super::super::mnmain::ext::H_lbAudioAx_80024030 = Some(heard);
            LEFT = None;
            ENTRY = Some(Entry { t, text: text.into(), left: None });
            let who = Typist { leave: |confirmed| LEFT = Some(confirmed), ..t.who };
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
    pub fn chars(s: &str) -> Vec<u32> {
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
