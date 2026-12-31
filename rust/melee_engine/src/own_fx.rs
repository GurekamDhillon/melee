//! The effects a costume brings: its own drawing in place of an effect's model. Looks only: the effect is made, moved,
//! counted and freed as ever, and nothing of the match is written. At its draw the model is walked like a re-simulated
//! frame's (the joints' matrices are the simulation's too) and the drawing is put where it stands.
use crate::arena::{SysScope, SysStatic};
use crate::{gxbridge, part_looks};
use core::cell::Cell;
use core::ffi::c_void;
use melee_fighter::tu::{ftdevice, ftmaterial};
use melee_gx::own_fx::{cards, compile_seed, quad, Drawing, MatchPrograms, PortPrograms, Quad, CORNERS, PRESET_COUNT};
use melee_gx::GxColor;
use melee_items::tu::item::ext::it_804D6D38;
use melee_items::tu::itdraw;
use melee_runtime::jobj::{JOBJ_HIDDEN, JOBJ_MTX_DIRTY};
use melee_runtime::mtx::{concat, inverse};
use melee_runtime::pose_capture;
use melee_runtime::tu::{cobj, displayfunc_native, gobj, gobj_native, jobj, pobj, texp};
use melee_types::*;
use melee_world::tu::efn::{efasync, eflib};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// What the costumes of one outfit bring. A move without an entry looks like the disc's.
#[derive(Clone, Copy)]
struct Set {
    auras: [Option<[GxColor; 3]>; 4],
    shine: Option<[GxColor; 3]>,
    /// The bolt, and the flash at the blaster in place of its red.
    laser: Option<[GxColor; 3]>,
    fire_bird: Option<[GxColor; 3]>,
}

/// Somebody has an effect of their own: until then the draw hooks do nothing.
static FX_ENABLED: AtomicBool = AtomicBool::new(false);
/// By fighter kind; None until the Toy Box gave one.
static TOY_BOX: Mutex<Option<[Option<Set>; 33]>> = Mutex::new(None);

fn table() -> std::sync::MutexGuard<'static, Option<[Option<Set>; 33]>> {
    TOY_BOX.lock().unwrap_or_else(|e| e.into_inner())
}

const SLOT_FAMILIES: [Drawing; 7] = [Drawing::Laser, Drawing::Shine, Drawing::FireBird, Drawing::Aura, Drawing::Aura, Drawing::Aura, Drawing::Aura];
const MAX_SEED_BYTES: usize = 4 + 2 * 8192;

type Palette = Option<[GxColor; 3]>;

impl Set {
    fn slots(self) -> [Palette; 7] {
        let [n, s, u, d] = self.auras;
        [self.laser, self.shine, self.fire_bird, n, s, u, d]
    }

    fn from_slots([laser, shine, fire_bird, n, s, u, d]: [Palette; 7]) -> Self {
        Self { laser, shine, fire_bird, auras: [n, s, u, d] }
    }
}

struct PortFx {
    kind: usize,
    set: Set,
    payload: String,
}

struct MatchFx {
    ports: [Option<PortFx>; 4],
    programs: [PortPrograms; 4],
    gpu: MatchPrograms,
    pending_local: Option<(u8, usize)>,
}

// Match/replay presentation lives outside the rollback state, like the local Workshop table.
static MATCH_FX: Mutex<Option<MatchFx>> = Mutex::new(None);

fn match_fx() -> std::sync::MutexGuard<'static, Option<MatchFx>> {
    MATCH_FX.lock().unwrap_or_else(|e| e.into_inner())
}

fn fighter_kind(ck: u8) -> Option<usize> {
    let rows = &raw const melee_fighter::tu::player::ftMapping_list;
    ((ck as usize) < unsafe { (*rows).len() }).then(|| unsafe { (*rows)[ck as usize].internal_id as usize })
        .filter(|&kind| kind < 33)
}

fn preset(family: Drawing, colors: [GxColor; 3]) -> Option<usize> {
    cards::PRESETS.iter().position(|p| p.1 == family && p.2 == colors[0].a >> 4)
}

/// One versioned record per port: fighter kind, seven palettes, five fixed FX1 slots.
/// A dash means stock colors and an empty seed slot means the first style for a card palette.
fn encode_port(kind: usize, set: Set, seeds: &[Option<&str>; PRESET_COUNT]) -> String {
    use std::fmt::Write;
    let mut out = format!("1:{kind}:");
    for (i, colors) in set.slots().into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if let Some(colors) = colors {
            for c in colors {
                write!(out, "{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a).unwrap();
            }
        } else {
            out.push('-');
        }
    }
    out.push(':');
    for (i, seed) in seeds.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(seed.unwrap_or(""));
    }
    out
}

fn decode_port(payload: &str) -> Option<(PortFx, PortPrograms)> {
    let mut fields = payload.splitn(4, ':');
    if fields.next()? != "1" {
        return None;
    }
    let kind = fields.next()?.parse::<usize>().ok().filter(|&kind| kind < 33)?;
    let mut colors = fields.next()?.split(',');
    let mut slots = [None; 7];
    for slot in &mut slots {
        let next = colors.next()?;
        if next != "-" {
            let hex = next.as_bytes();
            if hex.len() != 24 {
                return None;
            }
            let mut rgba = [0; 12];
            for (pair, byte) in hex.chunks_exact(2).zip(&mut rgba) {
                *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
            }
            *slot = Some(std::array::from_fn(|i| GxColor::new(rgba[4*i], rgba[4*i+1], rgba[4*i+2], rgba[4*i+3])));
        }
    }
    if colors.next().is_some() {
        return None;
    }
    let mut encoded = fields.next()?.split(',');
    let mut seeds = [None; PRESET_COUNT];
    for seed in &mut seeds {
        let value = encoded.next().unwrap_or_default();
        *seed = (value.len() <= MAX_SEED_BYTES && value.starts_with("FX1:") && value[4..].bytes().all(|b| b.is_ascii_hexdigit())).then_some(value);
    }
    if encoded.next().is_some() {
        return None;
    }
    let programs = std::array::from_fn(|i| {
        let used = slots.iter().zip(SLOT_FAMILIES).any(|(slot, family)| slot.is_some_and(|p| preset(family, p) == Some(i)));
        used.then(|| compile_seed(seeds[i]?).ok()).flatten()
    });
    for (i, program) in programs.iter().enumerate() {
        if program.is_none() {
            seeds[i] = None;
        }
    }
    for (slot, family) in slots.iter_mut().zip(SLOT_FAMILIES) {
        if let Some(colors) = slot {
            if preset(family, *colors).is_some_and(|i| programs[i].is_none()) {
                colors[0].a &= 15;
            }
        }
    }
    let set = Set::from_slots(slots);
    Some((PortFx { kind, set, payload: encode_port(kind, set, &seeds) }, programs))
}

fn local_payload(kind: usize, set: Set) -> String {
    let slots = set.slots();
    let seeds: [Option<String>; PRESET_COUNT] = std::array::from_fn(|i| {
        slots.iter().zip(SLOT_FAMILIES).any(|(slot, family)| slot.is_some_and(|p| preset(family, p) == Some(i)))
            .then(|| cards::saved_seed(i)).flatten()
    });
    encode_port(kind, set, &seeds.each_ref().map(|s| s.as_deref()))
}

/// Freeze the equipped effects and saved FX1 programs when the player locks in.
pub fn saved_effects(ck: u8) -> Option<String> {
    let kind = fighter_kind(ck)?;
    let set = (*table().as_ref()?.get(kind)?)?;
    Some(local_payload(kind, set))
}

/// Install a match or replay's presentation. On a fresh game process the Workshop may load after the link.
pub fn begin_match(payloads: [Option<&str>; 4], local: Option<(u8, u8)>) {
    let _sys = SysScope::enter();
    let mut ports = [const { None }; 4];
    let mut programs = std::array::from_fn(|_| std::array::from_fn(|_| None));
    for (i, payload) in payloads.into_iter().enumerate() {
        if let Some((port, code)) = payload.and_then(decode_port) {
            ports[i] = Some(port);
            programs[i] = code;
        }
    }
    let pending_local = local.and_then(|(port, ck)| {
        let i = port as usize;
        if i >= 4 || ports[i].is_some() {
            return None;
        }
        let kind = fighter_kind(ck)?;
        if let Some(set) = table().as_ref().and_then(|t| t[kind]) {
            let (fx, code) = decode_port(&local_payload(kind, set)).unwrap();
            ports[i] = Some(fx);
            programs[i] = code;
            None
        } else {
            Some((port, kind))
        }
    });
    FX_ENABLED.fetch_or(ports.iter().any(Option::is_some), Ordering::Relaxed);
    let gpu = MatchPrograms::new(&programs);
    *match_fx() = Some(MatchFx { ports, programs, gpu, pending_local });
}

pub fn clear_match() {
    let _sys = SysScope::enter();
    *match_fx() = None;
}

/// The saved presentation actually used by this port, for a per-game replay.
pub fn recorded_effects(port: u8, ck: u8) -> Option<String> {
    let kind = fighter_kind(ck)?;
    if let Some(m) = match_fx().as_ref() {
        return m.ports.get(port as usize)?.as_ref().filter(|fx| fx.kind == kind).map(|fx| fx.payload.clone());
    }
    (port == 0).then(|| saved_effects(ck)).flatten()
}

/// What the local player's fighter of this kind brings from now on.
pub fn toy_box(kind: usize, styles: [Palette; 3], auras: [Palette; 4]) {
    let [laser, shine, fire_bird] = styles;
    let any = styles.iter().chain(&auras).any(Option::is_some);
    let set = any.then_some(Set { auras, laser, shine, fire_bird });
    if let Some(slot) = table().get_or_insert([None; 33]).get_mut(kind) {
        *slot = set;
    }
    FX_ENABLED.fetch_or(any, Ordering::Relaxed);
    let _sys = SysScope::enter();
    if let Some(m) = match_fx().as_mut() {
        if let Some((port, _)) = m.pending_local.filter(|&(_, k)| k == kind) {
            if let Some(set) = set {
                let (fx, code) = decode_port(&local_payload(kind, set)).unwrap();
                m.ports[port as usize] = Some(fx);
                m.programs[port as usize] = code;
                m.gpu = MatchPrograms::new(&m.programs);
            }
            m.pending_local = None;
        }
    }
}

unsafe fn set_of_any(g: *mut HSD_GObj) -> Option<(Set, *mut Fighter)> {
    if g.is_null() || (*g).classifier != HSD_GOBJ_CLASS_FIGHTER as u16 {
        return None;
    }
    let fp = (*g).user_data as *mut Fighter;
    let (port, kind) = ((*fp).player_idx, (*fp).kind as usize);
    let set = if let Some(m) = match_fx().as_ref() {
        m.ports.get(port as usize)?.as_ref().filter(|p| p.kind == kind)?.set
    } else {
        if port != 0 {
            return None;
        }
        (*table().as_ref()?.get(kind)?)?
    };
    Some((set, fp))
}

unsafe fn set_of_fighter(g: *mut HSD_GObj) -> Option<(Set, *mut Fighter)> {
    set_of_any(g).filter(|(_, fp)| [Ft_Kind_Falco, Ft_Kind_Fox].contains(&(**fp).kind))
}

unsafe fn active_special_slot(fp: *const Fighter) -> Option<usize> {
    if (*fp).motion_id < 341 {
        return None;
    }
    let id = (*fp).x2068_attackID as u32;
    (FtMoveId_SpecialN..=FtMoveId_SpecialLw).contains(&id).then(|| (id - FtMoveId_SpecialN) as usize)
}

// Maps any fighter's spawned special-move article/projectile to (slot 0..4, draw_energy_halo).
#[allow(non_upper_case_globals)]
fn article_slot(kind: ItemKind) -> Option<(usize, bool)> {
    if !(48..=157).contains(&kind) || matches!(kind, 74..=77 | 125..=129 | 138..=139 | 142..=143) {
        return None;
    }
    let slot = match kind {
        56 | 57 | 60 | 61 | 66 | 67 | 83 | 84 | 86 | 95 | 97 | 98 | 108 | 109 | 120 => 1,
        69..=73 | 85 | 103 | 113 | 116 | 117 | 124 => 2,
        58 | 59 | 81 | 82 | 88 | 93 | 99 | 107 | 110 | 121 => 3,
        _ => 0,
    };
    let halo = !matches!(kind, 51 | 62 | 63 | 83 | 84 | 96 | 97 | 99 | 101..=104 | 113..=124);
    Some((slot, halo))
}

// An additive GPU shader accent around the fighter during special moves, preserving the original move and hitboxes.
fn special_draw(g: *mut HSD_GObj) {
    unsafe {
        if !seen() {
            return;
        }
        let Some((set, fp)) = set_of_any(g) else { return };
        let Some(slot) = active_special_slot(fp) else { return };
        let Some(colors) = set.auras[slot] else { return };
        let _sys = SysScope::enter();
        let f = &*fp;
        let view = (*cobj::HSD_CObjGetCurrent()).view_mtx;
        let Some((m, back)) = place(&view, (*g).hsd_obj.cast()) else { return };
        let s = height(&m).clamp(0.55, 1.55);
        let p = through(&view, [f.cur_pos.x, f.cur_pos.y + 6.4 * s, f.cur_pos.z]);
        let ext = 18.5 * s;
        let at = CORNERS.map(|c| ([p[0] + ext * (c[0] - 0.5), p[1] + ext * (c[1] - 0.5), p[2]], c));
        let q = Quad { drawing: Drawing::Aura, colors, age: f.cur_anim_frame.max(0.0) as u16, state: slot as u16, front: false, at };
        draw(q, f.player_idx, &back, &floor(&view, f), at);
    }
}

/// Fox's and Falco's effects.
const BANK: usize = 3;
/// In that bank: the reflector running, starting and hit, the Fire Bird's charge and flight, the blaster's flash.
const OURS: core::ops::Range<usize> = 0..6;
const SHINE_HIT: usize = 2;
const FLIGHT: usize = 4;
const FLASH: usize = 5;

/// Which entry of the bank `model` was made from.
unsafe fn entry(model: *mut HSD_JObj) -> Option<usize> {
    let bank = efasync::efAsync_DatEntries[BANK].data as *const EF_EffectDesc;
    if bank.is_null() || model.is_null() {
        return None;
    }
    OURS.into_iter().find(|&n| (*bank.add(n)).model_desc.joint as usize == (*model).id)
}

/// Loads the matrix of `model` for our quads: its place before the camera, and the way from there into the model.
unsafe fn place(view: &Mtx, model: *mut HSD_JObj) -> Option<(Mtx, Mtx)> {
    if (*model).flags & (JOBJ_MTX_DIRTY | JOBJ_HIDDEN) != 0 {
        return None;
    }
    let m = concat(view, &(*model).mtx);
    let back = inverse(&m)?;
    let s = gxbridge::shim();
    s.set_current_mtx(0);
    s.load_pos_mtx_imm(&m, 0);
    pose_capture::rigid(0, view.as_ptr(), m.as_ptr(), model);
    Some((m, back))
}

fn through(m: &Mtx, p: [f32; 3]) -> [f32; 3] {
    core::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}

/// What a height of 1 in the model has become.
fn height(m: &Mtx) -> f32 {
    (0..3).map(|r| m[r][1].powi(2)).sum::<f32>().sqrt()
}

const SHINE_R: f32 = 7.0;
const BEHIND: f32 = 4.0;
const OVER_FLOOR: f32 = 0.3;
const FEET: f32 = 3.0;

struct Floor {
    up: [f32; 3],
    h: f32,
    feet: f32,
}
const FLOATS: Floor = Floor { up: [0.0; 3], h: -1.0, feet: 1.0 };

unsafe fn floor(view: &Mtx, fp: *const Fighter) -> Floor {
    let (n, p) = ((*fp).coll_data.floor.normal, (*fp).cur_pos);
    let up = core::array::from_fn(|r| view[r][0] * n.x + view[r][1] * n.y + view[r][2] * n.z);
    let p = through(view, [p.x, p.y, p.z]);
    let h = dot(up, p) + OVER_FLOOR;
    if (*fp).ground_or_air != GA_Ground || h >= 0.0 {
        return FLOATS;
    }
    Floor { up, h, feet: (p[2] + FEET) / (p[2] - BEHIND) }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

type Corners = [([f32; 3], [f32; 3]); 4];

fn over_floor(f: &Floor, mut at: Corners) -> impl Iterator<Item = Corners> + '_ {
    let high = |i: usize| dot(f.up, at[i].0) + dot(f.up, at[(i + 1) % 4].0);
    let lowest = (0..4).min_by(|&a, &b| high(a).total_cmp(&high(b))).unwrap();
    at.rotate_left(lowest);
    let row = |h: f32| {
        [(0, 3), (1, 2)].map(|(b, t)| {
            let (low, high) = ((dot(f.up, at[b].0) - h).min(0.0), (dot(f.up, at[t].0) - h).max(1e-6));
            let mix = |a: [f32; 3], b: [f32; 3]| core::array::from_fn(|i| a[i] + (b[i] - a[i]) * low / (low - high));
            (mix(at[b].0, at[t].0), mix(at[b].1, at[t].1))
        })
    };
    let rows = [[at[0], at[1]], row(f.h / f.feet), row(f.h), [at[3], at[2]]];
    (0..3).filter(move |&i| rows[i] != rows[i + 1]).map(move |i| {
        [rows[i][0], rows[i][1], rows[i + 1][1], rows[i + 1][0]].map(|(p, [x, y, _])| {
            let k = [0.7, (f.h / dot(f.up, p)).clamp(f.feet, 1.0), 1.0][i];
            (p.map(|v| v * k), [x * k, y * k, k])
        })
    })
}

fn draw_quad(q: &Quad, port: u8) {
    let shim = gxbridge::shim();
    if let Some(m) = match_fx().as_ref() {
        m.gpu.quad(shim, q, port);
    } else {
        quad(shim, q);
    }
}

fn draw(q: Quad, port: u8, back: &Mtx, floor: &Floor, at: Corners) {
    for at in over_floor(floor, at) {
        draw_quad(&Quad { at: at.map(|(p, xyk)| (through(back, p), xyk)), ..q }, port);
    }
    displayfunc_native::ext::HSD_StateInvalidate(-1);
}

unsafe fn shine(colors: [GxColor; 3], fp: *mut Fighter, n: usize, model: *mut HSD_JObj) {
    let view = (*cobj::HSD_CObjGetCurrent()).view_mtx;
    let Some((m, back)) = place(&view, model) else { return };
    let age = (*fp).cur_anim_frame.max(0.0) as u16;
    let first = [ftFx_MS_SpecialLwStart, ftFx_MS_SpecialAirLwStart].contains(&((*fp).motion_id as u32));
    for front in [false, true] {
        let k = if front { 1.0 } else { 1.0 - BEHIND / m[2][3] };
        let e = SHINE_R / 0.72 * height(&m);
        let at = CORNERS.map(|c| ([k * (m[0][3] + e * (c[0] * 2.0 - 1.0)), k * (m[1][3] + e * (c[1] * 2.0 - 1.0)), k * m[2][3]], c));
        let state = if n == SHINE_HIT { age + 1 } else { 0 };
        let floor = if front { FLOATS } else { floor(&view, fp) };
        draw(Quad { drawing: Drawing::Shine, colors, age: if first { age } else { age + 2 }, state, front, at }, (*fp).player_idx, &back, &floor, at);
    }
}

const FLAME: [f32; 2] = [16.0, 19.0];
const FLAME_SIDE: f32 = 0.9;
const FLAME_AHEAD: f32 = -0.45;
const FLAME_BACK: [f32; 2] = [1.3, 2.15];
const CHARGE_MIDDLE: f32 = 7.0;

unsafe fn fire_bird(colors: [GxColor; 3], fp: *mut Fighter, n: usize, model: *mut HSD_JObj) {
    let view = (*cobj::HSD_CObjGetCurrent()).view_mtx;
    let Some((m, back)) = place(&view, model) else { return };
    let flight = n == FLIGHT;
    let (p, sign, age) = if flight {
        ([m[0][3], m[1][3], m[2][3]], -1.0, (*fp).mv.fx.SpecialHi.unk.max(0) as u16)
    } else {
        (through(&m, [0.0, CHARGE_MIDDLE, 0.0]), 1.0, (*fp).cur_anim_frame.max(0.0) as u16)
    };
    let size = sign * FLAME[flight as usize] * height(&m) / m[0][1].hypot(m[1][1]).max(1e-6);
    let (x, y) = (m[0][1] * size, m[1][1] * size);
    let k = 1.0 - BEHIND / p[2];
    let at = CORNERS.map(|c| {
        let (u, v) = (FLAME_AHEAD + c[1] * (FLAME_BACK[flight as usize] - FLAME_AHEAD), FLAME_SIDE * (c[0] * 2.0 - 1.0));
        ([k * (p[0] + u * x + v * y), k * (p[1] + u * y - v * x), k * p[2]], c)
    });
    draw(Quad { drawing: Drawing::FireBird, colors, age, state: flight as u16, front: false, at }, (*fp).player_idx, &back, &floor(&view, fp), at);
}

const LASER_TAIL: f32 = -11.15;
const LASER_H: f32 = 0.58;
const LASER_MARGIN: f32 = 3.0;

unsafe fn laser(colors: [GxColor; 3], port: u8, item: *const Item, model: *mut HSD_JObj, view: &Mtx) {
    let Some((m, back)) = place(view, model) else { return };
    let (tail, tip) = (through(&m, [0.0, 0.0, LASER_TAIL]), through(&m, [0.0; 3]));
    let size = |v: [f32; 3]| v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    let flight: [f32; 3] = core::array::from_fn(|i| tip[i] - tail[i]);
    let up = [flight[1] * tip[2] - flight[2] * tip[1], flight[2] * tip[0] - flight[0] * tip[2], flight[0] * tip[1] - flight[1] * tip[0]];
    let h = LASER_H * height(&m);
    let (len, edge) = (size(flight), LASER_MARGIN * h);
    let up = up.map(|x| x * edge / size(up) * up[1].signum());
    let at = CORNERS.map(|c| {
        let (p, x, y) = (if c[0] > 0.5 { tip } else { tail }, c[0] * 2.0 - 1.0, c[1] * 2.0 - 1.0);
        (through(&back, core::array::from_fn(|i| p[i] + x * edge / len * flight[i] + y * up[i])), c)
    });
    let state = (0.5 * len / h * 256.0) as u16;
    draw_quad(&Quad { drawing: Drawing::Laser, colors, age: (*item).xD44_lifeTimer.max(0.0) as u16, state, front: false, at }, port);
    displayfunc_native::ext::HSD_StateInvalidate(-1);
}

unsafe fn disc_laser(kind: ItemKind) -> *mut Article {
    *it_804D6D38.add((kind - It_Kind_Kuriboh) as usize)
}

unsafe fn shot(model: *mut HSD_JObj) -> Option<([GxColor; 3], u8, *const Item)> {
    let g = gobj_native::HSD_GObj_804D7814;
    if g.is_null() || (*g).classifier != HSD_GOBJ_CLASS_ITEM as u16 || (*g).hsd_obj as *mut HSD_JObj != model {
        return None;
    }
    let item = (*g).user_data as *const Item;
    let kind = (*item).kind;
    if ![It_Kind_Fox_Laser, It_Kind_Falco_Laser].contains(&kind) || (*item).xC4_article_data != disc_laser(kind) {
        return None;
    }
    let (set, fp) = set_of_fighter((*item).mex_original_owner)?;
    Some((set.laser?, (*fp).player_idx, item))
}

unsafe fn article_fx(model: *mut HSD_JObj) -> Option<([GxColor; 3], u8, usize, bool, *const Item)> {
    let g = gobj_native::HSD_GObj_804D7814;
    if g.is_null() || (*g).classifier != HSD_GOBJ_CLASS_ITEM as u16 || (*g).hsd_obj as *mut HSD_JObj != model {
        return None;
    }
    let item = (*g).user_data as *const Item;
    let (slot, halo) = article_slot((*item).kind)?;
    let owner = if !(*item).mex_original_owner.is_null() { (*item).mex_original_owner } else { (*item).owner };
    let (set, fp) = set_of_any(owner)?;
    Some((set.auras[slot]?, (*fp).player_idx, slot, halo, item))
}

unsafe fn seen() -> bool {
    FX_ENABLED.load(Ordering::Relaxed) && !pobj::DISCARD_HEADLESS && pobj::ext::gx_suppress_draws == 0
}

unsafe fn unseen(draw: impl FnOnce()) {
    gxbridge::shim().suppress_draws = true;
    draw();
    gxbridge::shim().suppress_draws = false;
}

unsafe fn flash(blaster: *mut HSD_GObj) -> Option<GxColor> {
    if blaster.is_null() || (*blaster).classifier != HSD_GOBJ_CLASS_ITEM as u16 {
        return None;
    }
    let item = (*blaster).user_data as *const Item;
    #[allow(non_upper_case_globals)]
    let disc = match (*item).kind {
        It_Kind_Fox_Blaster => disc_laser(It_Kind_Fox_Laser),
        It_Kind_Falco_Blaster => disc_laser(It_Kind_Falco_Laser),
        _ => return None,
    };
    let (set, fp) = set_of_fighter((*item).owner)?;
    set.laser.map(|p| GxColor::new(p[0].r, p[0].g, p[0].b, 255)).filter(|_| part_looks::article((*fp).player_idx as i32, disc) == disc)
}

fn tinted(c: _GXColor, to: GxColor) -> _GXColor {
    let (low, high) = (c.r.min(c.g).min(c.b), c.r.max(c.g).max(c.b));
    let mix = |to: u8| low + ((high - low) as u16 * to as u16 / 255) as u8;
    _GXColor { r: mix(to.r), g: mix(to.g), b: mix(to.b), a: c.a }
}

unsafe fn in_color(to: GxColor, draw: impl FnOnce()) {
    use texp::ext::hook;
    thread_local!(static TO: Cell<GxColor> = const { Cell::new(GxColor::new(0, 0, 0, 0)) });
    TO.set(to);
    let was = (hook::GXSetTevColor, hook::GXSetTevKColor);
    hook::GXSetTevColor = Some(|id, c| gxbridge::GXSetTevColor(id as u32, tinted(c, TO.get())));
    hook::GXSetTevKColor = Some(|id, c| gxbridge::GXSetTevKColor(id as u32, tinted(c, TO.get())));
    draw();
    (hook::GXSetTevColor, hook::GXSetTevKColor) = was;
}

fn item(model: *mut HSD_JObj, view: *mut c_void, pass: u32, mode: u32) {
    unsafe {
        let original = || jobj::HSD_JObjDispAll(model, view as *const Mtx, pass, mode);
        if seen() {
            if let Some((color, port, item)) = shot(model) {
                unseen(original);
                if (*model).flags & pass << 18 != 0 {
                    let _sys = SysScope::enter();
                    let view = if view.is_null() { &raw const (*cobj::HSD_CObjGetCurrent()).view_mtx } else { view as *const Mtx };
                    laser(color, port, item, model, &*view);
                }
                return;
            }
            if let Some((colors, port, slot, halo, item)) = article_fx(model) {
                in_color(GxColor::new(colors[1].r, colors[1].g, colors[1].b, 255), original);
                if halo && pass == gobj::HSD_GObj_80390EB8(2) {
                    let _sys = SysScope::enter();
                    let v = if view.is_null() { &(*cobj::HSD_CObjGetCurrent()).view_mtx } else { &*(view as *const Mtx) };
                    if let Some((m, back)) = place(v, model) {
                        let ext = (7.2 * height(&m)).clamp(4.0, 15.0);
                        let p = [m[0][3], m[1][3], m[2][3]];
                        let at = CORNERS.map(|c| ([p[0] + ext * (c[0] - 0.5), p[1] + ext * (c[1] - 0.5), p[2]], c));
                        let age = (*item).xD44_lifeTimer.max(0.0) as u16;
                        draw(Quad { drawing: Drawing::Aura, colors, age, state: slot as u16, front: false, at }, port, &back, &FLOATS, at);
                    }
                }
                return;
            }
        }
        original();
    }
}

const LAST_PASS: isize = 2;

fn effect(g: *mut HSD_GObj, pass: isize) {
    unsafe {
        let original = || gobj::HSD_GObj_JObjCallback(g, pass as _);
        if !seen() {
            return original();
        }
        let model = (*g).hsd_obj as *mut HSD_JObj;
        let of = (*((*g).user_data as *const EF_Effect)).parent_gobj;
        if let Some(n) = entry(model) {
            if n == FLASH {
                return match flash(of) {
                    Some(color) => in_color(color, original),
                    None => original(),
                };
            }
            if let Some((colors, fp)) = set_of_fighter(of).and_then(|(set, fp)| Some((if n <= SHINE_HIT { set.shine? } else { set.fire_bird? }, fp))) {
                unseen(original);
                if pass == LAST_PASS {
                    let _sys = SysScope::enter();
                    (if n <= SHINE_HIT { shine } else { fire_bird })(colors, fp, n, model);
                }
                return;
            }
        }
        if let Some((set, fp)) = set_of_any(of) {
            if let Some(colors) = active_special_slot(fp).and_then(|slot| set.auras[slot]) {
                return in_color(GxColor::new(colors[1].r, colors[1].g, colors[1].b, 255), original);
            }
        }
        original();
    }
}

const YELLOW: i32 = 48;
const LESS: u8 = 3;

fn overlay(f: *mut c_void) -> *mut c_void {
    unsafe {
        let fp = f as *mut Fighter;
        let of = ftdevice::ftco_800c0658(&mut *fp);
        if !FX_ENABLED.load(Ordering::Relaxed) {
            return of as _;
        }
        let flies = [ftFx_MS_SpecialHi, ftFx_MS_SpecialAirHi].contains(&((*fp).motion_id as u32)) && (*of).x28_colanim.i == YELLOW;
        if !flies || set_of_fighter((*fp).gobj).and_then(|(set, _)| set.fire_bird).is_none() {
            return of as _;
        }
        thread_local!(static WEAK: Cell<ColorOverlay> = Cell::new(ColorOverlay::zeroed()));
        let mut weak = *of;
        weak.x2C_hex.a /= LESS;
        WEAK.set(weak);
        WEAK.with(Cell::as_ptr) as _
    }
}

pub fn install() {
    unsafe {
        melee_fighter::tu::ftdrawcommon::SPECIAL_DRAW = Some(special_draw);
        eflib::ext::hook::HSD_GObj_JObjCallback = Some(effect);
        itdraw::ext::hook::HSD_JObjDispAll = Some(item);
        ftmaterial::ext::hook::ftCo_800C0658 = Some(overlay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_knows_its_entry() {
        let _g = crate::skins_host::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut bank: [EF_EffectDesc; 7] = core::array::from_fn(|_| EF_EffectDesc::zeroed());
        for (i, d) in bank.iter_mut().enumerate() {
            d.model_desc.joint = (0x100 * (i + 1)) as *mut _;
        }
        let mut model = HSD_JObj::zeroed();
        unsafe {
            let was = efasync::efAsync_DatEntries[BANK].data;
            assert_eq!(entry(&mut model), None);
            efasync::efAsync_DatEntries[BANK].data = bank.as_mut_ptr() as *mut _;
            let mut of = |id| {
                model.id = id;
                entry(&mut model)
            };
            assert_eq!((of(0x100), of(0x300), of(0x500), of(0x600), of(0x700), of(0)), (Some(0), Some(SHINE_HIT), Some(FLIGHT), Some(FLASH), None, None));
            efasync::efAsync_DatEntries[BANK].data = was;
        }
    }

    #[test]
    fn a_tint_leaves_white_and_grey() {
        let to = |r, g, b| {
            let c = tinted(_GXColor { r, g, b, a: 7 }, GxColor::new(0, 173, 240, 255));
            (c.r, c.g, c.b, c.a)
        };
        assert_eq!((to(255, 0, 0), to(255, 255, 255), to(90, 90, 90)), ((0, 173, 240, 7), (255, 255, 255, 7), (90, 90, 90, 7)));
    }

    #[test]
    fn the_dots_stay_over_the_floor() {
        let up = [0.0, 1.0, 0.0];
        let f = Floor { up, h: -10.0, feet: 97.0 / 104.0 };
        let at = CORNERS.map(|c| ([c[0] * 14.0 - 7.0, c[1] * 14.0 - 14.0, -104.0], c));
        for turn in 0..4 {
            let mut at = at;
            at.rotate_left(turn);
            let strips: std::vec::Vec<_> = over_floor(&f, at).collect();
            assert_eq!(strips.len(), 3);
            for (p, [x, y, k]) in strips.iter().flatten() {
                assert!((p[0] / p[2] * -104.0 - (x / k * 14.0 - 7.0)).abs() < 1e-3, "the same place on the screen");
                assert!((p[1] / p[2] * -104.0 - (y / k * 14.0 - 14.0)).abs() < 1e-3);
                assert!(p[1] > -10.001, "over the floor");
            }
            assert!(strips[1].iter().all(|(p, _)| (p[1] + 10.0).abs() < 1e-3 && p[2] < -96.9), "on it at the feet");
        }
        let whole: std::vec::Vec<_> = over_floor(&FLOATS, at).collect();
        assert_eq!(whole, [at]);
    }
}
