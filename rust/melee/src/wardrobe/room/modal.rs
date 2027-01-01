//! The room's menus and button prompts. The main stick moves a cursor, L/R are the tabs, A and B confirm and back
//! out, and X (the move), Y (the fighters) and Start (saving and leaving) each open one modal, which B or its own
//! button closes. The C-stick and D-pad stay with the camera and Z resets it.

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Menu {
    Item,
    Fighter,
    Room,
}

impl Menu {
    fn button(self) -> i32 {
        match self {
            Menu::Item => HSD_PAD_X,
            Menu::Fighter => HSD_PAD_Y,
            Menu::Room => HSD_PAD_START,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Open {
    menu: Menu,
    at: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Preview,
    Workshop,
    PropEdit,
    SaveAssembly,
    SaveSubtree,
    CopyCode,
    PasteCode,
    CycleAnim,
    FreezePose,
    ClearProps,
    Cards,
    Vanilla,
    Fighter(usize),
    Get,
    Save,
    Exit,
    Reload,
}

/// The fighters stand in a grid this wide.
const ACROSS: usize = 4;

/// What an open modal was painted from: it is repainted when this changes.
pub(super) type Shown = Option<(Open, usize, usize)>;

/// What a modal offers on this screen. With nothing, its button does nothing and its prompt is hidden.
fn entries(s: &Room, open: Open) -> Vec<Entry> {
    use Entry::*;
    match open.menu {
        Menu::Item if s.prop_editor.active => vec![SaveAssembly, SaveSubtree, CopyCode, PasteCode, CycleAnim, FreezePose, ClearProps],
        Menu::Item if s.bench.editing => vec![Cards, Vanilla],
        Menu::Item if s.slot >= SLOT_PROPS => vec![PropEdit, SaveAssembly, CopyCode, PasteCode, CycleAnim, FreezePose, ClearProps],
        Menu::Item if s.slot >= SLOT_MOVES => vec![Preview, Workshop],
        Menu::Item => vec![],
        Menu::Fighter => (0..melee_engine::props::profile::CAST_COUNT).map(Fighter).collect(),
        Menu::Room => {
            let get = (s.getting.is_none() && !missing(s).is_empty()).then_some(Get);
            let prop_tools: &[Entry] = if s.prop_editor.active {
                &[SaveAssembly, SaveSubtree, CopyCode, PasteCode, CycleAnim, FreezePose, ClearProps]
            } else if s.slot >= SLOT_PROPS {
                &[SaveAssembly, CopyCode, PasteCode]
            } else {
                &[]
            };
            get.into_iter().chain(prop_tools.iter().copied()).chain([Save, Exit, Reload]).collect()
        }
    }
}

fn first(menu: Menu) -> Open {
    Open { menu, at: 0 }
}

fn title(s: &Room, open: Open) -> &'static str {
    match open.menu {
        Menu::Item if s.prop_editor.active || s.slot >= SLOT_PROPS => "Props",
        Menu::Item if s.bench.editing => "Effect",
        Menu::Item => "Move",
        Menu::Fighter => "Fighter",
        Menu::Room => "Toy Box",
    }
}

fn label(s: &Room, entry: Entry) -> &'static str {
    match entry {
        Entry::Preview => "Preview",
        Entry::Workshop => "Effects workshop",
        Entry::PropEdit => "Prop editor",
        Entry::SaveAssembly => "Save as assembly",
        Entry::SaveSubtree => "Save selected stack",
        Entry::CopyCode => "Copy share code",
        Entry::PasteCode => "Paste share code",
        Entry::CycleAnim => ["Anim: Idle", "Anim: Landing", "Anim: Neutral-B", "Anim: Side-B", "Anim: Up-B", "Anim: Down-B"][s.prop_anim_idx % 6],
        Entry::FreezePose => if s.prop_editor.pose_frozen { "Resume pose" } else { "Freeze pose" },
        Entry::ClearProps => "Clear fighter props",
        Entry::Cards => "Edit cards",
        Entry::Vanilla => "Reset to vanilla",
        Entry::Fighter(ck) => cast_name(ck),
        Entry::Get => "Get outfits",
        Entry::Save => "Save as skin",
        Entry::Exit => "Back to menu",
        Entry::Reload => "Reload .fx / .glb",
    }
}

/// Says how something went, where the player is looking: the workshop's screen, or the box's tag.
pub(super) fn note(s: &mut Room, result: Result<String, String>) {
    let ok = result.is_ok();
    let text = match result {
        Ok(text) => {
            unsafe { hsd::sfxForward() };
            text
        }
        Err(e) => {
            eprintln!("Toy Box: {e}");
            unsafe { hsd::sfxBack() };
            e
        }
    };
    if s.bench.editing {
        s.bench.status = Some((80, text));
        refresh_crt(s);
    } else if s.prop_editor.active {
        s.prop_editor.push_status(text);
        refresh_crt(s);
    } else {
        replace_tag(s, paint_tag(&text, ok, false, None));
        s.notice = 150;
    }
}

unsafe fn run(s: &mut Room, entry: Entry) {
    s.open = None;
    match entry {
        Entry::Preview => {
            hsd::sfxForward();
            let demo = move_demo_for(s, s.slot - SLOT_MOVES);
            start_demo(s, Some(demo));
        }
        Entry::Workshop => {
            hsd::sfxForward();
            open_workshop(s);
        }
        Entry::PropEdit => {
            hsd::sfxForward();
            open_prop_editor(s, None);
        }
        Entry::SaveAssembly => {
            let res = save_current_assembly(s, false);
            note(s, res);
        }
        Entry::SaveSubtree => {
            let res = save_current_assembly(s, true);
            note(s, res);
        }
        Entry::CopyCode => {
            let res = copy_share_code(s);
            note(s, res);
        }
        Entry::PasteCode => {
            let res = paste_share_code(s);
            note(s, res);
        }
        Entry::CycleAnim => {
            hsd::sfxForward();
            s.prop_anim_idx = (s.prop_anim_idx + 1) % 6;
            s.prop_editor.pose_frozen = false;
            match s.prop_anim_idx {
                0 => start_demo(s, None),
                1 => start_demo(s, Some(Demo::Landing)),
                m => {
                    let demo = move_demo_for(s, m - 2);
                    start_demo(s, Some(demo));
                }
            }
            refresh_crt(s);
        }
        Entry::FreezePose => {
            hsd::sfxForward();
            s.prop_editor.pose_frozen = !s.prop_editor.pose_frozen;
            refresh_crt(s);
        }
        Entry::ClearProps => {
            hsd::sfxBack();
            s.roster_props.remove(&s.fk);
            s.prop_editor.reset_for_fighter(&[]);
            sync_fighter_props(s);
            autosave(s);
            refresh_crt(s);
            refresh_tag(s);
            note(s, Ok("Cleared props".into()));
        }
        Entry::Cards => {
            hsd::sfxForward();
            open_cards(s);
        }
        Entry::Vanilla => {
            s.worn[SLOT_MOVES + s.bench.slot] = None;
            autosave(s);
            refresh_tag(s);
            note(s, Ok("Reset to vanilla Melee".into()));
        }
        Entry::Fighter(ck) => {
            hsd::sfxForward();
            switch_fighter(s, ck);
            if s.bench.editing {
                let demo = move_demo_for(s, s.bench.slot);
                start_demo(s, Some(demo));
            }
        }
        Entry::Get => {
            hsd::sfxForward();
            if let Some(h) = nucleus_page::host() {
                (h.open)(&nucleus_page::PageQuery { can_install: true, ..Default::default() });
                s.getting = Some(Fetch { scans: crate::stage_looks::scans(), ..Fetch::default() });
            }
        }
        Entry::Save => {
            hsd::sfxForward();
            let shot = TABLE.shot(s.fk, &Mix::default(), None).expect("a fighter of the room has a wardrobe");
            let mut stand = mnfigure::Stand::new(shot);
            stand.show(&s.current);
            let _ = crate::stage_looks::shot();
            s.saving = Some(Shoot { stand, frames: 90, asked: false });
            replace_tag(s, paint_tag("Saving…", false, false, None));
        }
        Entry::Exit => {
            hsd::sfxBack();
            autosave(s);
            leave();
        }
        Entry::Reload => {
            let (ok, errs) = melee_gx::own_fx::cards::reload();
            let (glb_ok, glb_errs) = reload_custom_props();
            load_fighter(s, s.ck);
            let result = match errs.first().or_else(|| glb_errs.first()) {
                None => Ok(format!("Reloaded {ok} .fx, {glb_ok} .glb")),
                Some(e) => Err(e.clone()),
            };
            note(s, result);
            let demo = move_demo_for(s, if s.slot >= SLOT_MOVES && s.slot < SLOT_PROPS { s.slot - SLOT_MOVES } else { s.bench.slot });
            start_demo(s, Some(demo));
        }
    }
}

/// True when a modal opened, or was open and had this frame's buttons. `dx` / `dy` are the stick's step (up: +1).
pub(super) unsafe fn controls(s: &mut Room, press: i32, dx: i32, dy: i32) -> bool {
    let Some(mut open) = s.open else {
        // B with nothing to back out of asks for the way out
        let at_table = !s.bench.editing && !s.prop_editor.active;
        let menu = [Menu::Item, Menu::Fighter, Menu::Room].into_iter().find(|m| {
            // Inside the prop editor, X/Y belong directly to Delete/Duplicate rather than modals.
            if s.prop_editor.active && matches!(m, Menu::Item | Menu::Fighter) {
                return false;
            }
            press & m.button() != 0
        });
        let Some(menu) = menu.or((at_table && press & HSD_PAD_B != 0).then_some(Menu::Room)) else { return false };
        if !entries(s, first(menu)).is_empty() {
            hsd::sfxForward();
            let at = if menu == Menu::Fighter { s.ck } else { 0 };
            s.open = Some(Open { menu, at });
        }
        return true;
    };
    let list = entries(s, open);
    let across = if open.menu == Menu::Fighter { ACROSS } else { 1 };
    let step = dx * (across > 1) as i32 - dy * across as i32;
    if press & HSD_PAD_B != 0 || press & open.menu.button() != 0 {
        hsd::sfxBack();
        s.open = None;
    } else if step != 0 {
        hsd::sfxMove();
        open.at = (open.at as i32 + step).rem_euclid(list.len() as i32) as usize;
        s.open = Some(open);
    } else if press & HSD_PAD_A != 0 {
        run(s, list[open.at]);
    }
    true
}

/// The bar of prompts for the screen as it is. The card editor prints its own.
fn prompts(s: &Room) -> String {
    if s.open.is_some() {
        return "A Select     B Close".into();
    }
    if s.editor.is_some() {
        return String::new();
    }
    if s.prop_editor.active {
        return if s.prop_editor.mode == prop_editor::EditMode::Snap {
            "Stick/Mouse Aim     A/Click Snap     D-Pad Mode     R Center     Z Undo     START Share     B Back".into()
        } else {
            "D-Pad Mode     R Axis     L Fine     A Next     Y Dup     X Del     Z Undo     START Share     B Back".into()
        };
    }
    let mut bar: Vec<&str> = if s.bench.editing {
        vec!["A Mint", "B Back"]
    } else if s.slot >= SLOT_PROPS {
        vec!["A Place", "L/R Station"]
    } else {
        vec!["A Wear", "L/R Station"]
    };
    if !entries(s, first(Menu::Item)).is_empty() {
        bar.push(if s.bench.editing {
            "X Effect"
        } else if s.slot >= SLOT_PROPS {
            "X Edit props"
        } else {
            "X Move"
        });
    }
    bar.push("Y Fighter");
    if !s.bench.editing {
        bar.push("Z Reset view");
    }
    bar.push("START Menu");
    bar.join("     ")
}

fn texture(c: Canvas) -> Box<[u8]> {
    let pixels = c.tiles().remove(0).0;
    melee_engine::gxbridge::register_host_range(pixels.as_ptr(), pixels.len());
    pixels
}

fn centered(c: &mut Canvas, font: &mut Font, text: &str, y: f32, width: f32, size: f32, color: u32) {
    let mut style = TextStyle { bold: 1.3, ..TextStyle::plain(size, color) };
    style.size *= ((c.w as f32 - width) / measure(font, text, &style)).min(1.);
    let x = (c.w as f32 - measure(font, text, &style)) / 2.;
    c.text(font, text, x, y - style.size * 0.52, &style);
}

const PANEL: (f32, f32) = (512., 384.);
const BAR: (f32, f32) = (1024., 64.);

fn paint_bar(text: &str) -> Box<[u8]> {
    let mut c = Canvas::new(BAR.0, BAR.1, 1.);
    let mut font = Font::new();
    c.round_box(8., 4., BAR.0 - 16., BAR.1 - 8., 16., 0x10182ce0, 0x55b8e8ff, 3.);
    centered(&mut c, &mut font, text, BAR.1 / 2., 60., 30., 0xf4f0dcff);
    texture(c)
}

fn paint_panel(s: &Room, open: Open) -> Box<[u8]> {
    let mut c = Canvas::new(PANEL.0, PANEL.1, 1.);
    let mut font = Font::new();
    let list = entries(s, open);
    let across = if open.menu == Menu::Fighter { ACROSS } else { 1 };
    let rows = list.len().div_ceil(across);
    let (row, size) = if across > 1 {
        (42., 24.)
    } else if rows > 5 {
        (((PANEL.1 - 104.) / rows as f32).clamp(32., 48.), 23.)
    } else {
        (56., 29.)
    };
    let height = 86. + row * list.len().div_ceil(across) as f32;
    let top = (PANEL.1 - height) / 2.;
    c.round_box(16., top, PANEL.0 - 32., height, 22., 0x1c2233f4, 0xd49a42ff, 6.);
    centered(&mut c, &mut font, title(s, open), top + 40., 80., 40., 0xffc84eff);
    let wide = (PANEL.0 - 72.) / across as f32;
    for (i, &entry) in list.iter().enumerate() {
        let (x, y) = (36. + wide * (i % across) as f32, top + 70. + row * (i / across) as f32);
        let on = i == open.at;
        let (fill, edge) = if on { (0x1d4363ff, 0x66f4f0ff) } else { (0x151c2bff, 0x3b4863ff) };
        c.round_box(x + 4., y, wide - 8., row - 8., 10., fill, edge, if on { 3. } else { 1.5 });
        let mut style = TextStyle { bold: 1.3, ..TextStyle::plain(size, if on { 0xffc84eff } else { 0xf4f0dcff }) };
        let text = label(s, entry);
        style.size *= ((wide - 24.) / measure(&mut font, text, &style)).min(1.);
        let w = measure(&mut font, text, &style);
        c.text(&mut font, text, x + (wide - w) / 2., y + (row - 8.) / 2. - style.size * 0.52, &style);
    }
    texture(c)
}

/// Once a frame: repaint the bar and the open modal if what they show has changed.
pub(super) fn repaint(s: &mut Room) {
    let text = prompts(s);
    if text != s.bar.0 {
        let next = if text.is_empty() { Box::default() } else { paint_bar(&text) };
        retire_tex(&mut s.retired_tags, std::mem::replace(&mut s.bar, (text, next)).1);
    }
    let shown = s.open.map(|open| (open, s.ck, s.slot));
    if shown != s.panel.0 {
        let next = s.open.map_or_else(Box::default, |open| paint_panel(s, open));
        retire_tex(&mut s.retired_tags, std::mem::replace(&mut s.panel, (shown, next)).1);
    }
}

/// The bar and the modal over the finished scene, in the 640 x 480 of the screen.
pub(super) unsafe fn draw(s: &Room) {
    use melee_runtime::tu::hsd_3A76::ext as gx;
    if !cobj::HSD_CObjSetCurrent(s.hud) {
        return;
    }
    textured_quads(cobj_world::HSD_CObjGetViewingMtxPtr(s.hud));
    gx::GXSetZMode(0, GX_ALWAYS as _, 0);
    for (buf, (w, h), [x, y, sw, sh]) in [
        (&s.bar.1, BAR, [64., 438., 512., 32.]),
        (&s.panel.1, PANEL, [160., 108., 320., 240.]),
    ] {
        if buf.is_empty() {
            continue;
        }
        let mut tex: GXTexObj = std::mem::zeroed();
        gx::GXInitTexObj(&mut tex, buf.as_ptr().cast_mut(), w as _, h as _, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
        gx::GXLoadTexObj(&mut tex, 0);
        textured_quad([[x, -y, 0.], [x + sw, -y, 0.], [x + sw, -y - sh, 0.], [x, -y - sh, 0.]], [0., 0., w, h], w, h);
    }
    cobj::HSD_CObjEndCurrent();
}

/// One menu step from the main stick: its stronger axis, pressed at 40% of its travel and released under 25%, then
/// repeated after 300 ms every 100 ms. `held` is the direction and how many frames it has been held.
pub(super) fn stick_step(held: &mut ((i32, i32), u32), x: i8, y: i8) -> (i32, i32) {
    let (x, y) = (x as i32, y as i32);
    let on = if held.0 == (0, 0) { 32 } else { 20 };
    let dir = if x.abs().max(y.abs()) < on {
        (0, 0)
    } else if x.abs() > y.abs() {
        (x.signum(), 0)
    } else {
        (0, y.signum())
    };
    *held = (dir, if dir == held.0 { held.1.saturating_add(1) } else { 0 });
    let due = held.1 == 0 || held.1 >= 18 && (held.1 - 18) % 6 == 0;
    if due { dir } else { (0, 0) }
}

#[cfg(test)]
mod tests {
    use super::stick_step;

    #[test]
    fn stick_steps_once_then_repeats_on_one_axis() {
        let mut held = ((0, 0), 0);
        assert_eq!(stick_step(&mut held, 0, 31), (0, 0), "under 40%");
        let steps: Vec<usize> = (0..31).filter(|&f| {
            // a diagonal that leans right steps right only
            let y = if f == 0 { 30 } else { 25 };
            stick_step(&mut held, 40, y) == (1, 0)
        }).collect();
        assert_eq!(steps, [0, 18, 24, 30]);
        assert_eq!(stick_step(&mut held, 22, 0), (0, 0));
        assert_eq!(held.0, (1, 0), "still held over 25%");
        stick_step(&mut held, 19, 0);
        assert_eq!(held.0, (0, 0));
    }
}
