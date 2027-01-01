//! The menus, which open at the right so that the fighter stays in view. Everything that can be done to a thing is
//! written out here by name: left and right change a value, A does an action, B goes back.
use super::*;
use melee_engine::props::profile;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Menu {
    Prop(u32),
    Numbers(u32),
    /// What the hand is at on its shelf.
    Item,
    Fighter,
    Room,
}

impl Menu {
    /// The fighters stand in a grid.
    pub fn across(self) -> usize {
        if self == Menu::Fighter { 4 } else { 1 }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Open {
    pub menu: Menu,
    pub at: usize,
}

pub(super) struct Row {
    pub text: String,
    pub value: Option<String>,
    /// It takes something away.
    pub warn: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Adjust,
    Colour,
    Motion,
    Attach,
    Duplicate,
    Mirror,
    Exact,
    Hide,
    TakeOff,
    Number(usize),
    PutOn,
    SaveSet,
    Paste,
    OnlySet,
    CopySet,
    DeleteSet,
    Tune,
    Cards,
    Play,
    Vanilla,
    WholeOutfit,
    NoOutfit,
    SaveSkin,
    CopyLook,
    Redo,
    Get,
    NoProps,
    Reload,
    Leave,
    Fighter(usize),
}

fn entries(s: &Room, menu: Menu) -> Vec<Entry> {
    use Entry::*;
    match menu {
        Menu::Prop(_) => vec![Adjust, Colour, Motion, Attach, Duplicate, Mirror, Exact, Hide, TakeOff],
        Menu::Numbers(_) => (0..7).map(Number).collect(),
        Menu::Item if s.slot == SLOT_SETS => {
            let own = s.assemblies.get(s.cursors[SLOT_SETS]).is_some_and(|a| !a.builtin);
            [PutOn, OnlySet, CopySet, SaveSet, Paste].into_iter().chain(own.then_some(DeleteSet)).collect()
        }
        Menu::Item if s.slot >= SLOT_PROPS => vec![PutOn, SaveSet, Paste],
        Menu::Item if s.slot >= SLOT_MOVES => vec![Tune, Cards, Play, Vanilla],
        Menu::Item => vec![WholeOutfit, NoOutfit],
        Menu::Fighter => (0..profile::CAST_COUNT).map(Fighter).collect(),
        Menu::Room => {
            let get = (s.getting.is_none() && !missing(s).is_empty()).then_some(Get);
            [SaveSkin, CopyLook, Redo].into_iter().chain(get).chain([NoProps, Reload, Leave]).collect()
        }
    }
}

pub(super) fn title(s: &Room, menu: Menu) -> String {
    let prop = |id| adjust::find(placed(s), id).map_or_else(String::new, |p| adjust::name(&p.prop));
    match menu {
        Menu::Prop(id) => prop(id),
        Menu::Numbers(id) => format!("{}: exact", prop(id)),
        Menu::Item => s.compartments[s.slot].get(s.cursors[s.slot]).map_or_else(String::new, |it| it.name.clone()),
        Menu::Fighter => "Fighter".into(),
        Menu::Room => "Toy Box".into(),
    }
}

pub(super) fn rows(s: &Room, menu: Menu) -> Vec<Row> {
    entries(s, menu).into_iter().map(|e| Row {
        text: text(s, menu, e),
        value: value(s, menu, e),
        warn: matches!(e, Entry::TakeOff | Entry::NoOutfit | Entry::NoProps | Entry::DeleteSet),
    }).collect()
}

fn prop_of<'a>(s: &'a Room, menu: Menu) -> Option<&'a PropInstance> {
    match menu {
        Menu::Prop(id) | Menu::Numbers(id) => adjust::find(placed(s), id),
        _ => None,
    }
}

fn text(s: &Room, menu: Menu, entry: Entry) -> String {
    match entry {
        Entry::Adjust => "Adjust",
        Entry::Colour => "Colour",
        Entry::Motion => "Motion",
        Entry::Attach => "Attach to",
        Entry::Duplicate => "Duplicate",
        Entry::Mirror => "Mirror to the other side",
        Entry::Exact => "Exact numbers",
        Entry::Hide if prop_of(s, menu).is_some_and(|p| !p.visible) => "Show",
        Entry::Hide => "Hide",
        Entry::TakeOff => "Take off",
        Entry::Number(i) => ["Left / right", "Up / down", "Forward / back", "Tilt", "Turn", "Lean", "Size"][i],
        Entry::PutOn if s.slot == SLOT_SETS => "Add to what I am wearing",
        Entry::PutOn => "Put on without adjusting",
        Entry::SaveSet => "Save what I am wearing as a set",
        Entry::Paste => "Paste a share code",
        Entry::OnlySet => "Wear only this set",
        Entry::CopySet | Entry::CopyLook => "Copy share code",
        Entry::DeleteSet => "Delete this set",
        Entry::Tune => "Tune the effect",
        Entry::Cards => "Edit cards",
        Entry::Play => "Play the move",
        Entry::Vanilla => "Back to normal Melee",
        Entry::WholeOutfit => "Wear the whole outfit",
        Entry::NoOutfit => "Take off everything",
        Entry::SaveSkin => "Save as skin (works in Slippi)",
        Entry::Redo => "Redo",
        Entry::Get => "Get more outfits",
        Entry::NoProps => "Take off all props",
        Entry::Reload => "Reload my files",
        Entry::Leave => "Leave the Toy Box",
        Entry::Fighter(ck) => cast_name(ck),
    }
    .into()
}

fn value(s: &Room, menu: Menu, entry: Entry) -> Option<String> {
    let p = prop_of(s, menu)?;
    Some(match entry {
        Entry::Colour => adjust::tint(p).into(),
        Entry::Motion => p.behaviour.name().into(),
        Entry::Attach => adjust::attached(placed(s), p),
        Entry::Number(i @ 0..=2) => format!("{:.2}", p.position[i]),
        Entry::Number(i @ 3..=5) => format!("{:.0}", p.rotation_deg[i - 3]),
        Entry::Number(_) => format!("{}%", adjust::size(s.fk, p)),
        _ => return None,
    })
}

pub(super) unsafe fn open(s: &mut Room, menu: Menu) {
    if entries(s, menu).is_empty() || menu == Menu::Item && s.compartments[s.slot].is_empty() {
        return;
    }
    hsd::sfxForward();
    s.history.settle();
    s.open = Some(Open { menu, at: if menu == Menu::Fighter { s.ck } else { 0 } });
}

unsafe fn change(s: &mut Room, menu: Menu, entry: Entry, at: usize, by: i32) {
    let (Menu::Prop(id) | Menu::Numbers(id)) = menu else { return };
    if value(s, menu, entry).is_none() {
        return;
    }
    hsd::sfxMove();
    mark(s, Some(at));
    let (fk, now) = (s.fk, prop_of(s, menu).map_or(100, |p| adjust::size(s.fk, p)));
    let props = worn_props(s);
    if entry == Entry::Attach {
        if let Some(prof) = profile::by_fk(fk) {
            adjust::attach(prof, props, id, by);
        }
    } else if let Some(p) = props.iter_mut().find(|p| p.id == id) {
        match entry {
            Entry::Colour => adjust::step_tint(p, by),
            Entry::Motion => p.behaviour = p.behaviour.step(by),
            Entry::Number(i @ 0..=2) => p.position[i] += 0.1 * by as f32,
            Entry::Number(i @ 3..=5) => p.rotation_deg[i - 3] += 5. * by as f32,
            Entry::Number(_) => adjust::grow(fk, p, (now + 5 * by).max(5) as f32 / now.max(1) as f32),
            _ => {}
        }
        *p = p.clone().clamped();
    }
    autosave(s);
}

/// Put on what the hand is at, as it comes; with `only`, in place of every other prop.
pub(super) unsafe fn put_on(s: &mut Room, only: bool) -> Result<Option<u32>, String> {
    let Some(item) = s.compartments[s.slot].get(s.cursors[s.slot]).cloned() else { return Ok(None) };
    let was = look(s);
    if only {
        worn_props(s).clear();
    }
    let added = match &item.kind {
        Kind::Prop { id } => Some(adjust::put(worn_props(s), id)?),
        Kind::Assembly { index } => {
            let set = s.assemblies.get(*index).cloned().ok_or("That set is gone")?;
            props::assembly::spawn_assembly(worn_props(s), &set)?;
            None
        }
        _ => None,
    };
    s.history.mark(was, None);
    s.trying = false;
    mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
    autosave(s);
    toast(s, format!("Put on {}", item.name));
    Ok(added)
}

/// Says how something went.
pub(super) fn note(s: &mut Room, result: Result<String, String>) {
    match &result {
        Ok(_) => unsafe { hsd::sfxForward() },
        Err(e) => {
            eprintln!("Toy Box: {e}");
            unsafe { hsd::sfxBack() }
        }
    }
    toast(s, result.unwrap_or_else(|e| e));
}

unsafe fn run(s: &mut Room, menu: Menu, entry: Entry) {
    s.open = None;
    s.history.settle();
    let id = prop_of(s, menu).map_or(0, |p| p.id);
    let move_slot = s.slot.clamp(SLOT_MOVES, SLOT_PROPS - 1) - SLOT_MOVES;
    match entry {
        Entry::Adjust => {
            hsd::sfxForward();
            if s.adjust.is_none() {
                adjust::enter(s, id, false);
            }
        }
        Entry::Duplicate | Entry::Mirror => {
            adjust::close(s);
            let was = look(s);
            match adjust::copy(worn_props(s), id, entry == Entry::Mirror) {
                Ok(new) => {
                    s.history.mark(was, None);
                    adjust::enter(s, new, true);
                    note(s, Ok(if entry == Entry::Mirror { "Mirrored" } else { "Duplicated" }.into()));
                }
                Err(e) => note(s, Err(e)),
            }
        }
        Entry::Exact => {
            hsd::sfxForward();
            s.open = Some(Open { menu: Menu::Numbers(id), at: 0 });
        }
        Entry::Hide => {
            mark(s, None);
            let visible = worn_props(s).iter_mut().find(|p| p.id == id).is_some_and(|p| {
                p.visible = !p.visible;
                p.visible
            });
            autosave(s);
            note(s, Ok(if visible { "Shown" } else { "Hidden" }.into()));
        }
        Entry::TakeOff => {
            let name = title(s, menu);
            mark(s, None);
            adjust::remove(worn_props(s), id);
            autosave(s);
            hsd::sfxBack();
            toast(s, format!("Took off {name}. Z puts it back"));
        }
        Entry::PutOn => {
            if let Err(e) = put_on(s, false) {
                note(s, Err(e));
            }
        }
        Entry::OnlySet => {
            if let Err(e) = put_on(s, true) {
                note(s, Err(e));
            }
        }
        Entry::SaveSet => {
            let res = save_set(s);
            note(s, res);
        }
        Entry::Paste => {
            let res = paste_share_code(s);
            note(s, res);
        }
        Entry::CopySet => {
            let set = s.assemblies.get(s.cursors[SLOT_SETS]).cloned();
            note(s, set.ok_or("That set is gone".into()).and_then(|a| copy_share_code(&a.name, &a.props)));
        }
        Entry::CopyLook => {
            let name = format!("{} Look", cast_name(s.ck));
            let res = copy_share_code(&name, placed(s));
            note(s, res);
        }
        Entry::DeleteSet => {
            mark(s, None);
            let name = s.assemblies.remove(s.cursors[SLOT_SETS]).name;
            let res = sets_changed(s);
            note(s, res.map(|()| format!("Deleted {name}. Z puts it back")));
        }
        Entry::Tune | Entry::Cards => {
            hsd::sfxForward();
            s.bench.editing = true;
            s.zoom = 0.;
            sync_bench(s);
            if entry == Entry::Cards {
                open_cards(s);
            }
        }
        Entry::Play => {
            hsd::sfxForward();
            let demo = move_demo_for(s, move_slot);
            start_demo(s, Some(demo));
        }
        Entry::Vanilla => {
            mark(s, None);
            s.worn[s.slot] = None;
            s.trying = false;
            autosave(s);
            note(s, Ok(format!("{} is normal again", cast_move(s.ck, move_slot))));
        }
        Entry::WholeOutfit => {
            let line = |it: &Item| if let Kind::Piece { have, .. } = &it.kind { Some(have.outfit.line) } else { None };
            let chosen = line(&s.compartments[s.slot][s.cursors[s.slot]]);
            let all = std::array::from_fn(|i| s.compartments[i].iter().position(|it| line(it) == chosen).or(s.worn[i]));
            wear(s, all, "Wearing the whole outfit".into());
        }
        Entry::NoOutfit => wear(s, [None; SLOT_MOVES], "Took off the outfit. Z puts it back".into()),
        Entry::Fighter(ck) => {
            hsd::sfxForward();
            switch_fighter(s, ck);
        }
        Entry::Redo => {
            let now = look(s);
            match s.history.redo(now) {
                Some(next) => {
                    bring_back(s, next);
                    note(s, Ok("Done again".into()));
                }
                None => note(s, Ok("Nothing to redo".into())),
            }
        }
        Entry::NoProps => {
            mark(s, None);
            worn_props(s).clear();
            s.trying = false;
            autosave(s);
            note(s, Ok("Took off all props. Z puts them back".into()));
        }
        Entry::Get => {
            hsd::sfxForward();
            if let Some(h) = nucleus_page::host() {
                (h.open)(&nucleus_page::PageQuery { can_install: true, ..Default::default() });
                s.getting = Some(Fetch { scans: crate::stage_looks::scans(), ..Fetch::default() });
            }
        }
        Entry::SaveSkin => {
            hsd::sfxForward();
            let worn = s.worn;
            dress(s, std::array::from_fn(|i| worn[i]));
            let (fk, props) = (s.fk, placed(s).to_vec());
            let mut shot = TABLE.shot(fk, &Mix::default(), None).expect("a fighter of the room has a wardrobe");
            if props.iter().any(|p| p.visible) {
                // a hat stands over the head
                shot.half *= 1.3;
            }
            let mut stand = mnfigure::Stand::new(shot);
            stand.show(&s.current);
            stand.trees.iter().for_each(|&tree| ink(fk, tree));
            stand.with = Some(Box::new(move |view, tree| props::render::draw_on_jobj_tree(fk, tree, view, &props)));
            let _ = crate::stage_looks::shot();
            s.saving = Some(Shoot { stand, frames: 90, asked: false });
            toast(s, "Saving...".into());
        }
        Entry::Reload => {
            let (ok, errs) = melee_gx::own_fx::cards::reload();
            let (glb_ok, glb_errs) = reload_custom_props();
            load_fighter(s, s.ck);
            let wrong = errs.into_iter().chain(glb_errs).next();
            note(s, wrong.map_or(Ok(format!("Read {ok} effects and {glb_ok} models")), Err));
        }
        Entry::Leave => {
            hsd::sfxBack();
            adjust::close(s);
            autosave(s);
            leave();
        }
        Entry::Colour | Entry::Motion | Entry::Attach | Entry::Number(_) => {}
    }
}

/// An open menu has the frame's buttons. `dx` / `dy` are the stick's step (up: +1).
pub(super) unsafe fn controls(s: &mut Room, open: Open, press: i32, dx: i32, dy: i32) {
    let Open { menu, at } = open;
    let list = entries(s, menu);
    let across = menu.across() as i32;
    let step = if across > 1 { dx - dy * across } else { -dy };
    if press & HSD_PAD_B != 0 {
        hsd::sfxBack();
        s.history.settle();
        s.open = if let Menu::Numbers(id) = menu {
            let at = entries(s, Menu::Prop(id)).iter().position(|e| *e == Entry::Exact).unwrap_or(0);
            Some(Open { menu: Menu::Prop(id), at })
        } else {
            None
        };
    } else if step != 0 {
        hsd::sfxMove();
        s.open = Some(Open { menu, at: (at as i32 + step).rem_euclid(list.len() as i32) as usize });
    } else if value(s, menu, list[at]).is_some() {
        let by = dx + (press & HSD_PAD_A != 0) as i32;
        if by != 0 {
            change(s, menu, list[at], at, by);
        }
    } else if press & HSD_PAD_A != 0 {
        run(s, menu, list[at]);
    }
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
