//! Adjust: a prop on the fighter's body, in the hand. The stick slides it over the body, R held turns it and L held
//! resizes it; the mouse drags it. One visit is one step of undo.
use super::*;
use melee_engine::props::{
    glb_import,
    model::{euler_deg, quat_from_euler_deg, resolve_instance, Mat4, Parent, MAX_PROPS_PER_FIGHTER},
    profile::{self, FighterProfile},
    snap::{about, camera_ray, carry, Contact, Posed},
};

/// Prop colours; the first leaves the prop as it was made.
const TINTS: [(&str, [u8; 4]); 12] = [
    ("Original", [255, 255, 255, 255]),
    ("Crimson", [245, 72, 72, 255]),
    ("Ember", [255, 148, 48, 255]),
    ("Gold", [255, 214, 72, 255]),
    ("Lime", [112, 232, 92, 255]),
    ("Emerald", [46, 204, 148, 255]),
    ("Cyan", [72, 224, 255, 255]),
    ("Cobalt", [76, 136, 255, 255]),
    ("Violet", [176, 108, 255, 255]),
    ("Magenta", [255, 96, 198, 255]),
    ("Obsidian", [44, 48, 60, 255]),
    ("Silver", [196, 204, 220, 255]),
];

pub(super) struct Adjust {
    pub id: u32,
    start: Look,
    /// It was put on for this visit: B takes it off again.
    fresh: bool,
    /// The prop as this module left it: when a menu or undo changed it, where it touches is looked for again.
    seen: Option<PropInstance>,
    /// Where it touches the body, in its socket's space, as the fighter can be turned; and in the world.
    touch: Option<Contact>,
    pub contact: Option<Contact>,
}

/// Which hold is down, for the prompts.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Hold {
    Slide,
    Turn,
    Size,
}

pub(super) fn find(props: &[PropInstance], id: u32) -> Option<&PropInstance> {
    props.iter().find(|p| p.id == id)
}

pub(super) fn name(prop: &str) -> String {
    glb_import::lookup_name(prop).unwrap_or_else(|| prop.to_string())
}

fn room_for_one(props: &[PropInstance]) -> Result<u32, String> {
    if props.len() >= MAX_PROPS_PER_FIGHTER {
        return Err(format!("{MAX_PROPS_PER_FIGHTER} props is the most a fighter can wear"));
    }
    Ok(props.iter().map(|p| p.id).max().unwrap_or(0) + 1)
}

/// A prop where it goes by itself.
pub(super) fn put(props: &mut Vec<PropInstance>, prop: &str) -> Result<u32, String> {
    let id = room_for_one(props)?;
    let socket = glb_import::lookup_default_socket(prop).ok_or_else(|| format!("Unknown prop: {prop}"))?;
    props.push(PropInstance::new(id, prop, socket));
    Ok(id)
}

/// A second one beside it, or with `mirror` on the fighter's other side.
pub(super) fn copy(props: &mut Vec<PropInstance>, id: u32, mirror: bool) -> Result<u32, String> {
    let new = room_for_one(props)?;
    let mut p = find(props, id).ok_or("It is not there any more")?.clone();
    p.id = new;
    if mirror {
        if let Parent::Socket(s) = p.parent {
            p.parent = Parent::Socket(s.mirror());
        }
        p.position[0] = -p.position[0];
        p.rotation_deg[1] = -p.rotation_deg[1];
        p.rotation_deg[2] = -p.rotation_deg[2];
    } else {
        p.position[0] += 0.35;
    }
    props.push(p.clamped());
    Ok(new)
}

/// Take one off; what was on it goes on what it was on.
pub(super) fn remove(props: &mut Vec<PropInstance>, id: u32) {
    let Some(at) = props.iter().position(|p| p.id == id) else { return };
    let gone = props.remove(at);
    props.iter_mut().filter(|p| p.parent == Parent::Prop(id)).for_each(|p| p.parent = gone.parent);
}

fn hangs_on(props: &[PropInstance], mut id: u32, ancestor: u32) -> bool {
    for _ in 0..props.len() {
        match find(props, id).map(|p| p.parent) {
            Some(Parent::Prop(up)) if up == ancestor => return true,
            Some(Parent::Prop(up)) => id = up,
            _ => return false,
        }
    }
    false
}

/// The next thing it can be attached to: the parts of the body, then the other props.
pub(super) fn attach(prof: &FighterProfile, props: &mut [PropInstance], id: u32, step: i32) {
    let others = props.iter().filter(|o| o.id != id && !hangs_on(props, o.id, id)).map(|o| Parent::Prop(o.id));
    let to: Vec<Parent> = prof.available_sockets().into_iter().map(Parent::Socket).chain(others).collect();
    let Some(p) = props.iter_mut().find(|p| p.id == id) else { return };
    let at = to.iter().position(|t| *t == p.parent).unwrap_or(0) as i32;
    p.parent = to[(at + step).rem_euclid(to.len() as i32) as usize];
    p.position = [0.; 3];
}

pub(super) fn attached(props: &[PropInstance], p: &PropInstance) -> String {
    match p.parent {
        Parent::Socket(s) => s.name().to_string(),
        Parent::Prop(id) => find(props, id).map_or_else(String::new, |p| name(&p.prop)),
    }
}

pub(super) fn tint(p: &PropInstance) -> &'static str {
    TINTS.iter().find(|t| t.1 == p.tint).map_or("Custom", |t| t.0)
}

pub(super) fn step_tint(p: &mut PropInstance, step: i32) {
    let at = TINTS.iter().position(|t| t.1 == p.tint).unwrap_or(0) as i32;
    p.tint = TINTS[(at + step).rem_euclid(TINTS.len() as i32) as usize].1;
}

/// Its size against the one it is put on with, wherever it is now.
fn whole(fk: usize, p: &PropInstance) -> f32 {
    p.scale[1].abs() * profile::by_fk(fk).map_or(1., |prof| prof.fit(&p.prop, p.parent)[1])
}

pub(super) fn size(fk: usize, p: &PropInstance) -> i32 {
    (100. * whole(fk, p)).round() as i32
}

pub(super) fn grow(fk: usize, p: &mut PropInstance, by: f32) {
    let now = whole(fk, p).max(1e-4);
    let by = (now * by).clamp(0.05, 4.) / now;
    p.scale = p.scale.map(|v| v * by);
}

/// The world frame that a prop's own position and turn are in.
fn axes(prof: &FighterProfile, posed: &Posed, props: &[PropInstance], p: &PropInstance, parent: Parent) -> Option<Mat4> {
    match parent {
        Parent::Socket(s) => posed.socket(s),
        Parent::Prop(id) => {
            let on = resolve_instance(prof, props, find(props, id)?, glb_import::lookup_fit_and_default)?;
            Some(posed.socket(on.socket)?.mul(&prof.socket_or_fallback(on.socket).local.inverse()?).mul(&on.bone_local))
        }
    }
    .filter(|_| parent != Parent::Prop(p.id))
}

/// Move a prop by `m` in the world and hang it on `to`, as large as it was.
fn place(prof: &FighterProfile, posed: &Posed, props: &[PropInstance], p: &PropInstance, m: &Mat4, to: Parent) -> Option<PropInstance> {
    let (old, new) = (axes(prof, posed, props, p, p.parent)?, axes(prof, posed, props, p, to)?);
    let back = new.inverse()?;
    let mut out = p.clone();
    out.parent = to;
    out.position = back.transform_point(m.transform_point(old.transform_point(p.position)));
    let own = Mat4::from_trs([0.; 3], quat_from_euler_deg(p.rotation_deg), [1.; 3]);
    out.rotation_deg = euler_deg(&back.rotation().mul(&m.rotation()).mul(&old.rotation()).mul(&own));
    let long = |m: &Mat4| (m.0[0][0].powi(2) + m.0[1][0].powi(2) + m.0[2][0].powi(2)).sqrt();
    let (was, is, k) = (prof.fit(&p.prop, p.parent), prof.fit(&p.prop, to), long(&old) / long(&new));
    out.scale = std::array::from_fn(|i| p.scale[i] * k * was[i] / is[i].max(1e-4));
    Some(out.clamped())
}

/// The prop's middle and its own up, in the world.
fn middle(prof: &FighterProfile, posed: &Posed, props: &[PropInstance], p: &PropInstance) -> Option<([f32; 3], [f32; 3])> {
    let r = resolve_instance(prof, props, p, glb_import::lookup_fit_and_default)?;
    let world = posed.socket(r.socket)?.mul(&prof.socket_or_fallback(r.socket).local.inverse()?).mul(&r.bone_local);
    Some((world.transform_point(glb_import::lookup_center(&p.prop)), world.transform_normal([0., 1., 0.])))
}

fn away(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = sub(a, b);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// Where a contact goes when it is pushed across the picture: along the side of the body it is on, along an edge when it
/// meets one, and over a gap to what is behind it.
fn slide(posed: &Posed, from: &Contact, eye: [f32; 3], right: [f32; 3], up: [f32; 3], [dx, dy]: [f32; 2]) -> Option<Contact> {
    let ray = |p| norm(sub(p, eye));
    let side = |far| posed.under(eye, ray(from.at), far).map_or(f32::MAX, |c| away(c.at, from.at));
    let far = side(true) + 0.05 < side(false);
    let to = |x: f32, y: f32| {
        let p = add(from.at, add(scale3(right, x), scale3(up, y)));
        posed.under(eye, ray(p), far)
    };
    let long = dx.hypot(dy);
    to(dx, dy)
        .or_else(|| (dx.abs() > 0.4 * long).then(|| to(dx, 0.))?)
        .or_else(|| (dy.abs() > 0.4 * long).then(|| to(0., dy))?)
        .or_else(|| (1..=20).find_map(|k| to(dx / long * 0.2 * k as f32, dy / long * 0.2 * k as f32)))
}

pub(super) unsafe fn enter(s: &mut Room, id: u32, fresh: bool) {
    close(s);
    s.adjust = Some(Adjust { id, start: look(s), fresh, seen: None, touch: None, contact: None });
    s.open = None;
    s.zoom = 0.;
    start_demo(s, None);
}

/// The visit ends with things as they are, and is one step of undo.
pub(super) fn close(s: &mut Room) {
    let Some(a) = s.adjust.take() else { return };
    let now = look(s);
    if a.fresh {
        s.history.forget(&now);
    } else if now != a.start {
        s.history.mark(a.start, None);
    }
    s.trying = false;
    autosave(s);
}

/// Z: back to how this visit began, and then the steps before it.
pub(super) unsafe fn undo(s: &mut Room) -> bool {
    let Some(a) = &s.adjust else { return false };
    let start = a.start.clone();
    if start == look(s) {
        return false;
    }
    bring_back(s, start);
    true
}

pub(super) fn hold(pad: &HSD_PadStatus) -> Hold {
    let down = |key, analog| pad.button as i32 & key != 0 || analog > 0.3;
    if down(HSD_PAD_R, pad.nml_analogR) {
        Hold::Turn
    } else if down(HSD_PAD_L, pad.nml_analogL) {
        Hold::Size
    } else {
        Hold::Slide
    }
}

pub(super) unsafe fn controls(s: &mut Room, pad: &HSD_PadStatus) {
    let Some(a) = &s.adjust else { return };
    let (id, press) = (a.id, pad.trigger as i32);
    if press & HSD_PAD_A != 0 {
        let kept = find(placed(s), id).map_or_else(String::new, |p| name(&p.prop));
        close(s);
        mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
        return toast(s, format!("Kept {kept}"));
    }
    if press & HSD_PAD_B != 0 {
        hsd::sfxBack();
        let (start, fresh) = (a.start.clone(), a.fresh);
        bring_back(s, start);
        close(s);
        if fresh {
            let now = look(s);
            if let Some(was) = s.history.undo(now) {
                bring_back(s, was);
            }
        }
        return;
    }
    if press & HSD_PAD_X != 0 {
        return modal::open(s, modal::Menu::Prop(id));
    }
    if let Some(moved) = s.skin.take().and_then(|skin| {
        let moved = drive(s, pad, &skin.posed(s.fighter));
        s.skin = Some(skin);
        moved
    }) {
        if let Some(p) = worn_props(s).iter_mut().find(|p| p.id == id) {
            *p = moved;
        }
    }
}

/// One frame of the stick and the mouse: the prop as they leave it, if they moved it.
unsafe fn drive(s: &mut Room, pad: &HSD_PadStatus, posed: &Posed) -> Option<PropInstance> {
    let props = placed(s).to_vec();
    let prof = profile::by_fk(s.fk)?;
    let a = s.adjust.as_mut()?;
    let p = find(&props, a.id)?;
    let (at, up_own) = middle(prof, posed, &props, p)?;

    let to_world = |c: &Contact| {
        let m = posed.socket(c.socket)?;
        Some(Contact { at: m.transform_point(c.at), normal: m.transform_normal(c.normal), ..*c })
    };
    if a.seen.as_ref() != Some(p) {
        a.touch = None;
        a.seen = Some(p.clone());
    }
    let on_body = matches!(p.parent, Parent::Socket(_));
    a.contact = if on_body { a.touch.as_ref().and_then(to_world).or_else(|| posed.nearest(at)) } else { None };

    let view = (*s.cam).view_mtx;
    let (right, up): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| view[0][i]), std::array::from_fn(|i| view[1][i]));
    let dead = |v: f32| if v.abs() > 0.16 { v } else { 0. };
    let (x, y) = (dead(pad.nml_stickX), dead(pad.nml_stickY));
    let mouse = melee_platform::main_loop::poll_mouse();
    let mut to = a.contact;
    let moved = if mouse.wheel != 0 {
        let mut p = p.clone();
        grow(s.fk, &mut p, 1.06f32.powi(mouse.wheel));
        Some(p)
    } else if mouse.held && on_body {
        let (eye, dir) = camera_ray(&view, FOV, 4. / 3., mouse.at[0], mouse.at[1]);
        to = posed.under(eye, dir, false).or(to);
        place(prof, posed, &props, p, &carry(&a.contact?, &to?), Parent::Socket(to?.socket))
    } else if x == 0. && y == 0. {
        None
    } else {
        match hold(pad) {
            Hold::Size => {
                let mut p = p.clone();
                grow(s.fk, &mut p, 1. + 0.02 * if y != 0. { y } else { x });
                Some(p)
            }
            Hold::Turn => {
                let (axis, by) = if x.abs() > y.abs() { (up_own, x) } else { (right, -y) };
                let pivot = axes(prof, posed, &props, p, p.parent)?.transform_point(p.position);
                place(prof, posed, &props, p, &about(pivot, pivot, &Mat4::turn(axis, 0.05 * by)), p.parent)
            }
            Hold::Slide if on_body => {
                to = slide(posed, &a.contact?, s.eye, right, up, [0.14 * x, 0.14 * y]).or(to);
                place(prof, posed, &props, p, &carry(&a.contact?, &to?), Parent::Socket(to?.socket))
            }
            Hold::Slide => {
                let by = add(scale3(right, 0.14 * x), scale3(up, 0.14 * y));
                place(prof, posed, &props, p, &about([0.; 3], by, &Mat4::IDENTITY), p.parent)
            }
        }
    };
    a.contact = to;
    a.touch = to.and_then(|c| {
        let back = posed.socket(c.socket)?.inverse()?;
        Some(Contact { at: back.transform_point(c.at), normal: back.transform_normal(c.normal), ..c })
    });
    a.seen = moved.clone().or(a.seen.take());
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_engine::props::model::SocketId;

    #[test]
    fn copies_mirrors_and_what_was_on_a_removed_prop() {
        let mut props = Vec::new();
        let cone = put(&mut props, "traffic_cone").unwrap();
        assert_eq!(props[0].parent, Parent::Socket(SocketId::Head));
        props[0].parent = Parent::Socket(SocketId::HandL);
        props[0].position = [0.5, 0.2, 0.1];
        let other = copy(&mut props, cone, true).unwrap();
        assert_eq!((props[1].parent, props[1].position[0]), (Parent::Socket(SocketId::HandR), -0.5));
        props[1].parent = Parent::Prop(cone);
        assert!(hangs_on(&props, other, cone) && !hangs_on(&props, cone, other));
        // the cone cannot go on what hangs on it
        let falco = profile::by_fk(22).unwrap();
        for _ in 0..40 {
            attach(falco, &mut props, cone, 1);
            assert_ne!(props[0].parent, Parent::Prop(other));
        }
        let parent = props[0].parent;
        remove(&mut props, cone);
        assert_eq!((props.len(), props[0].parent), (1, parent));
        while put(&mut props, "traffic_cone").is_ok() {}
        assert_eq!(props.len(), MAX_PROPS_PER_FIGHTER);
    }
}
