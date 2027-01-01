//! Offline Collection room Toy Box & FX Workshop across all 26 Melee fighters.
use super::{Closet, Costume, Have, Job, Made, Mix, Shelf, Slot, FIGHTERS, TABLE};
use melee_data::modreg::ModSet;
use crate::setflow::paint::{measure, Canvas, Font, TextStyle};
use melee_engine::figure::Action;
use melee_gx::{readback::Captured, GxColor};
use melee_modes::tu::{
    gmscdata, hsd, mncharsel,
    mnevent::ext::{HSD_JObjAnimAll, HSD_JObjReqAnimAll},
    mnfigure,
    nucleus_page::{self, Net, State},
};
use melee_modhost::ui::fighter_art::Pic;
use melee_runtime::tu::{archive, cobj, cobj_world, controller, gobj, gobj_native, gobjgxlink, gobjproc, gobjuserdata, jobj, lbarchive, lobj};
use melee_types::*;
use std::collections::{BTreeMap, HashMap};
use std::ffi::{c_void, CStr};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::vec::Vec;

mod adjust;
mod bench;
mod clipboard;
mod cupboard;
mod editor;
mod hud;
mod modal;
mod props_bake;
mod undo;
use bench::{
    cast_move, cast_name, cast_tabs, decode_tune, encode_tune, is_native_spacie, special_actions, tune_gx, tune_palette, Bench, Tune, CK_TO_FK,
};
use melee_engine::props::{self, assembly::Assembly, model::PropInstance};

/// The room's saved mixes and effect files.
fn home() -> PathBuf {
    crate::data_home::dir().unwrap_or_default().join("toybox")
}

fn props_file() -> PathBuf {
    home().join("props.txt")
}

fn assemblies_file() -> PathBuf {
    home().join("assemblies.txt")
}

fn custom_props_dir() -> PathBuf {
    home().join("custom_props")
}

fn decode_glb_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((w, h, img.into_raw()))
}

fn reload_custom_props() -> (usize, Vec<String>) {
    props::glb_import::load_custom_dir(&custom_props_dir(), Some(decode_glb_image))
}

/// The unported trophy Collection's scene is the room (Melee.rs > Toybox enters its mode).
pub unsafe fn install() {
    let scene = gmscdata::scenes.iter_mut().find(|s| s.kind as u32 == GS_TOY_COLLECTION as u32).expect("scene table");
    scene.on_enter = Some(enter);
    scene.on_frame = None;
    // the effects are in matches from the start, not only after a visit
    match SaveStore::read() {
        Ok(store) => effects(&store),
        Err(e) => eprintln!("Toy Box: {e}"),
    }
    melee_engine::props::set_opponent_props_visible(crate::cfg::flag("opponent_props", true));
    let (custom_n, custom_errs) = reload_custom_props();
    if custom_n > 0 {
        eprintln!("Toy Box: loaded {custom_n} custom .glb prop(s)");
    }
    for e in custom_errs {
        eprintln!("Toy Box custom_props: {e}");
    }
    match props::save::read_file(&props_file()) {
        Ok(store) => props::load_toy_box_store(&store),
        Err(e) => eprintln!("Toy Box props: {e}"),
    }
}

/// Back to the Melee.rs page the room was entered from. The scene's end runs the Collection state's exit
/// (`gm_801BED14`), which goes to the menus.
unsafe fn leave() {
    melee_modes::tu::menu_rows::back_from_toybox();
    melee_modes::tu_ext::gm_801A4B60();
}

type Tree = *mut HSD_JObj;
type Palette = [[u8; 3]; 3];

const COMPARTMENTS: usize = 13;
const SAVED_COMPARTMENTS: usize = 9;
const SLOT_MOVES: usize = 5;
const SLOT_PROPS: usize = 9;
const SLOT_MELEE_PROPS: usize = 10;
const SLOT_SHAPES: usize = 11;
const SLOT_SETS: usize = 12;
/// One of these stands beside the fighter, with its shelves.
const FURNITURE: [(&str, Range<usize>); 3] = [("OUTFITS", 0..SLOT_MOVES), ("MOVES", SLOT_MOVES..SLOT_PROPS), ("PROPS", SLOT_PROPS..COMPARTMENTS)];
/// The special moves are named after the fighter's.
const SHELVES: [&str; COMPARTMENTS] = ["HEAD", "BACK", "BODY", "LEGS", "SHOES", "", "", "", "", "PROPS", "MELEE", "SHAPES", "SETS"];
const HOME: f32 = -6.8;
const FOV: f32 = 32.;

fn furniture(slot: usize) -> usize {
    FURNITURE.iter().position(|f| f.1.contains(&slot)).unwrap_or(0)
}

const UV_HEX_CORE: [f32; 4] = [660., 540., 836., 716.];
const UV_HEX_RIM: [f32; 4] = [844., 540., 1020., 716.];
const UV_BEAM: [f32; 4] = [660., 726., 1016., 790.];
const UV_BOLT: [f32; 4] = [660., 796., 1016., 860.];
const UV_FLAME: [f32; 4] = [660., 868., 836., 1020.];
const UV_BURST: [f32; 4] = [844., 868., 1020., 1020.];

const SPOTS: [[f32; 3]; 9] = [
    [0.1, 4.5, -4.4],
    [4.4, 4.5, -4.6],
    [8.65, 4.5, -4.1],
    [0., 2.15, 0.1],
    [4.05, 2.15, -0.22],
    [8.45, 2.15, 0.3],
    [0.45, 0.35, 4.6],
    [4.45, 0.35, 4.45],
    [8.7, 0.35, 4.15],
];

struct Spec {
    slot: Slot,
    key: &'static str,
    name: &'static str,
    box4: [f32; 4],
    scale: f32,
    angle: f32,
}

// Hand-measured bounds for Falco's 49 pieces; the rest of the 26-fighter cast auto-frames from TABLE.shot.
const FALCO_PIECES: &[Spec] = &[
    Spec { slot: Slot::Head, key: "phoenix", name: "Coronet crown", box4: [-1.0, 1.15, 12.87, 18.40], scale: 0.42, angle: 0.53 },
    Spec { slot: Slot::Head, key: "kings", name: "Winged crown", box4: [-1.41, 1.11, 12.87, 19.30], scale: 0.42, angle: 0.53 },
    Spec { slot: Slot::Head, key: "gravewrought", name: "Plague mask", box4: [-0.53, 1.33, 9.99, 19.52], scale: 0.42, angle: -0.32 },
    Spec { slot: Slot::Head, key: "lanternkeepers", name: "Captain's cap", box4: [-0.87, 1.89, 13.38, 18.92], scale: 0.42, angle: 0.28 },
    Spec { slot: Slot::Head, key: "overclocked", name: "Interceptor", box4: [-0.45, 1.0, 10.03, 17.00], scale: 0.42, angle: -0.44 },
    Spec { slot: Slot::Head, key: "tidewake", name: "Crane mask", box4: [-0.51, 0.83, 10.03, 16.93], scale: 0.42, angle: -0.35 },
    Spec { slot: Slot::Head, key: "hollow", name: "Straw hat", box4: [-0.53, 1.55, 13.43, 18.93], scale: 0.42, angle: -0.15 },
    Spec { slot: Slot::Head, key: "regalia", name: "Plumed crown", box4: [-0.54, -0.21, 13.88, 20.24], scale: 0.42, angle: -0.38 },
    Spec { slot: Slot::Head, key: "heatwave", name: "Sun visor", box4: [-0.49, 1.56, 12.08, 14.83], scale: 0.44, angle: 0.12 },
    Spec { slot: Slot::Head, key: "static", name: "Star shades", box4: [-0.48, 1.59, 12.50, 16.99], scale: 0.44, angle: -0.13 },
    Spec { slot: Slot::Back, key: "phoenix", name: "Emberwing cape", box4: [0.01, -0.90, 1.80, 11.80], scale: 0.31, angle: 2.75 },
    Spec { slot: Slot::Back, key: "kings", name: "Royal cape", box4: [0.01, 0.42, 4.47, 12.42], scale: 0.36, angle: 2.65 },
    Spec { slot: Slot::Back, key: "gravewrought", name: "Candle chapel", box4: [0.44, -1.35, 7.53, 11.33], scale: 0.48, angle: 3.05 },
    Spec { slot: Slot::Back, key: "lanternkeepers", name: "Star wings", box4: [0.25, -1.89, 8.35, 13.94], scale: 0.38, angle: 2.92 },
    Spec { slot: Slot::Back, key: "overclocked", name: "Blade wings", box4: [1.96, -4.86, 8.10, 15.40], scale: 0.29, angle: 3.05 },
    Spec { slot: Slot::Back, key: "tidewake", name: "Storm fans", box4: [0.88, -3.28, 7.03, 13.58], scale: 0.33, angle: 2.95 },
    Spec { slot: Slot::Back, key: "hollow", name: "Grinning sack", box4: [-0.05, -0.33, 7.96, 12.55], scale: 0.44, angle: 3.02 },
    Spec { slot: Slot::Back, key: "heatwave", name: "Rescue buoy", box4: [0.27, -1.30, 7.49, 14.74], scale: 0.36, angle: 2.95 },
    Spec { slot: Slot::Back, key: "static", name: "Heart guitar", box4: [1.21, 0.21, 6.81, 16.67], scale: 0.31, angle: 2.98 },
    Spec { slot: Slot::Body, key: "phoenix", name: "Ember uniform", box4: [-0.49, 1.25, 4.99, 12.30], scale: 0.31, angle: 0.24 },
    Spec { slot: Slot::Body, key: "kings", name: "Fur mantle", box4: [-0.49, 1.25, 4.99, 12.18], scale: 0.31, angle: 0.24 },
    Spec { slot: Slot::Body, key: "gravewrought", name: "Doctor coat", box4: [-0.49, 0.95, 3.44, 12.18], scale: 0.30, angle: -0.22 },
    Spec { slot: Slot::Body, key: "lanternkeepers", name: "Officer coat", box4: [-0.49, 1.25, 4.99, 12.20], scale: 0.31, angle: 0.18 },
    Spec { slot: Slot::Body, key: "overclocked", name: "Cyber plate", box4: [-0.49, 1.58, 4.99, 12.18], scale: 0.31, angle: -0.25 },
    Spec { slot: Slot::Body, key: "tidewake", name: "Crane haori", box4: [-0.48, 1.26, 4.01, 12.18], scale: 0.29, angle: -0.18 },
    Spec { slot: Slot::Body, key: "hollow", name: "Straw coat", box4: [-0.45, 1.57, 4.21, 12.50], scale: 0.28, angle: 0.16 },
    Spec { slot: Slot::Body, key: "regalia", name: "Duke coat", box4: [-0.49, 0.95, 4.99, 12.18], scale: 0.31, angle: -0.24 },
    Spec { slot: Slot::Body, key: "heatwave", name: "Rescue shirt", box4: [-0.28, 0.97, 6.70, 12.18], scale: 0.36, angle: 0.15 },
    Spec { slot: Slot::Body, key: "static", name: "Spiked jacket", box4: [-0.49, 1.16, 4.99, 12.18], scale: 0.31, angle: -0.20 },
    Spec { slot: Slot::Legs, key: "phoenix", name: "Obsidian trousers", box4: [-0.30, 1.15, 2.94, 7.50], scale: 0.46, angle: 0.22 },
    Spec { slot: Slot::Legs, key: "kings", name: "King trousers", box4: [-0.30, 1.15, 2.94, 7.50], scale: 0.46, angle: 0.28 },
    Spec { slot: Slot::Legs, key: "gravewrought", name: "Dark breeches", box4: [-0.30, 1.15, 2.94, 7.50], scale: 0.46, angle: -0.24 },
    Spec { slot: Slot::Legs, key: "lanternkeepers", name: "Dress trousers", box4: [-0.30, 1.15, 2.94, 7.50], scale: 0.46, angle: 0.20 },
    Spec { slot: Slot::Legs, key: "overclocked", name: "Mech thighs", box4: [-0.42, 1.15, 2.94, 7.50], scale: 0.46, angle: -0.28 },
    Spec { slot: Slot::Legs, key: "tidewake", name: "Storm hakama", box4: [-0.30, 1.15, 2.94, 7.50], scale: 0.46, angle: -0.18 },
    Spec { slot: Slot::Legs, key: "hollow", name: "Patched pants", box4: [-0.35, 1.06, 2.27, 7.50], scale: 0.43, angle: 0.22 },
    Spec { slot: Slot::Legs, key: "regalia", name: "Silk breeches", box4: [-0.25, 0.89, 1.32, 7.50], scale: 0.40, angle: -0.25 },
    Spec { slot: Slot::Legs, key: "heatwave", name: "Board shorts", box4: [-0.36, 0.99, 3.67, 8.16], scale: 0.46, angle: 0.18 },
    Spec { slot: Slot::Legs, key: "static", name: "Stage pants", box4: [-0.30, 1.15, 2.94, 7.50], scale: 0.46, angle: -0.20 },
    Spec { slot: Slot::Shoes, key: "phoenix", name: "Talon boots", box4: [-0.80, 1.60, -0.10, 4.75], scale: 0.28, angle: 0.56 },
    Spec { slot: Slot::Shoes, key: "kings", name: "Gold greaves", box4: [-0.79, 1.47, -0.09, 4.19], scale: 0.29, angle: 0.58 },
    Spec { slot: Slot::Shoes, key: "gravewrought", name: "Iron boots", box4: [-1.09, 1.84, -0.07, 4.12], scale: 0.28, angle: 0.52 },
    Spec { slot: Slot::Shoes, key: "lanternkeepers", name: "Winged boots", box4: [-0.46, 0.88, -0.08, 4.26], scale: 0.29, angle: 0.60 },
    Spec { slot: Slot::Shoes, key: "overclocked", name: "Jet greaves", box4: [-0.61, 0.95, -0.08, 4.42], scale: 0.29, angle: 0.55 },
    Spec { slot: Slot::Shoes, key: "tidewake", name: "Wave sandals", box4: [-0.84, 1.57, -0.07, 3.97], scale: 0.28, angle: 0.56 },
    Spec { slot: Slot::Shoes, key: "hollow", name: "Scarecrow boots", box4: [-0.93, 1.65, -0.11, 3.97], scale: 0.29, angle: 0.54 },
    Spec { slot: Slot::Shoes, key: "regalia", name: "Court shoes", box4: [-0.79, 1.56, -0.10, 2.39], scale: 0.30, angle: 0.60 },
    Spec { slot: Slot::Shoes, key: "heatwave", name: "Flip-flops", box4: [-0.68, 1.47, -0.12, 1.23], scale: 0.31, angle: 0.58 },
    Spec { slot: Slot::Shoes, key: "static", name: "Rocker boots", box4: [-0.81, 1.57, -0.09, 3.82], scale: 0.29, angle: 0.55 },
];

pub(super) const fn rgb(hex: u32) -> [u8; 3] {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

const DEFAULT_MOVES: [Palette; 4] = [
    [rgb(0xd81828), rgb(0xff444c), rgb(0xfff0f0)],
    [rgb(0x2266e8), rgb(0x66ccff), rgb(0xf0fcff)],
    [rgb(0xd83810), rgb(0xff9420), rgb(0xfff6a8)],
    [rgb(0x1c78e8), rgb(0x66e6ff), rgb(0xf2ffff)],
];

// Nine starter move presets per special slot (Neutral-B, Side-B, Up-B, Down-B), paired with the nine lines.
const STARTER_MOVES: [[(&str, Tune); 9]; 4] = [
    [
        ("Royal lance", [0, 0, 0, 4, 5, 4, 4]),
        ("Blight needle", [2, 1, 3, 4, 5, 5, 5]),
        ("Starlight ray", [1, 2, 8, 4, 5, 5, 4]),
        ("Overclock beam", [0, 3, 1, 5, 6, 5, 5]),
        ("Squall bolt", [1, 4, 8, 4, 5, 5, 4]),
        ("Harvest hex", [2, 5, 5, 4, 5, 6, 5]),
        ("Crimson rapier", [0, 6, 2, 4, 5, 4, 5]),
        ("Sunflare shot", [1, 7, 7, 5, 6, 5, 4]),
        ("Amp riff", [2, 8, 4, 5, 6, 6, 6]),
    ],
    [
        ("Crown surge", [0, 0, 2, 4, 5, 4, 4]),
        ("Wraith step", [1, 1, 3, 4, 5, 5, 4]),
        ("Astral wake", [5, 2, 8, 4, 5, 5, 5]),
        ("Cyber flash", [3, 3, 1, 5, 6, 5, 6]),
        ("Tide dash", [4, 4, 8, 4, 5, 5, 4]),
        ("Lantern flare", [2, 5, 5, 5, 5, 5, 4]),
        ("Velvet strike", [1, 6, 6, 4, 5, 4, 5]),
        ("Tropics burst", [2, 7, 7, 5, 6, 5, 5]),
        ("Stage blitz", [3, 8, 4, 5, 6, 6, 6]),
    ],
    [
        ("Solar phoenix", [0, 11, 2, 4, 5, 4, 4]),
        ("Soul pyre", [0, 1, 3, 4, 5, 5, 4]),
        ("Comet plume", [2, 2, 8, 4, 5, 5, 5]),
        ("Plasma burner", [0, 3, 1, 5, 6, 5, 5]),
        ("Tempest surge", [1, 4, 8, 4, 5, 5, 4]),
        ("Bonfire crow", [1, 5, 5, 5, 6, 6, 4]),
        ("Velvet blaze", [0, 6, 2, 4, 5, 4, 5]),
        ("Tropics flare", [2, 7, 7, 5, 6, 5, 5]),
        ("Pyro solo", [1, 8, 4, 5, 6, 6, 6]),
    ],
    [
        ("Crown prism", [0, 2, 2, 4, 5, 4, 4]),
        ("Wraith ward", [0, 1, 3, 4, 5, 5, 4]),
        ("Lantern seal", [1, 2, 0, 4, 5, 4, 4]),
        ("Neon matrix", [2, 3, 1, 5, 6, 5, 5]),
        ("Tide mirror", [1, 4, 8, 4, 5, 5, 4]),
        ("Jack-o'-ward", [0, 5, 5, 4, 5, 5, 4]),
        ("Crest jewel", [2, 6, 2, 4, 5, 4, 4]),
        ("Sunset prism", [1, 7, 7, 5, 6, 5, 4]),
        ("Stage strobe", [0, 8, 4, 5, 6, 6, 6]),
    ],
];

#[derive(Clone)]
enum Kind {
    Piece {
        have: Have,
        figure: Rc<mnfigure::Figure>,
        hidden: Vec<bool>,
    },
    Move {
        pal: Palette,
        gx: [GxColor; 3],
        tune: Option<Tune>,
        token: String,
    },
    Prop {
        id: String,
    },
    Assembly {
        index: usize,
    },
}

#[derive(Clone)]
struct Item {
    name: String,
    kind: Kind,
    box4: [f32; 4],
    scale: f32,
    angle: f32,
}

#[derive(Clone, Copy)]
enum Demo {
    Landing,
    Laser(Palette, [GxColor; 3]),
    Shine(Palette, [GxColor; 3]),
    Fire(Palette, [GxColor; 3]),
    Aura(usize, Palette, [GxColor; 3]),
}

struct SaveStore {
    active_ck: usize,
    customs: Vec<Vec<(String, Tune)>>,
    worn: HashMap<usize, [String; SAVED_COMPARTMENTS]>,
}

impl Default for SaveStore {
    fn default() -> Self {
        Self {
            active_ck: 20,
            customs: vec![Vec::new(); 26 * 4],
            worn: HashMap::new(),
        }
    }
}

fn card_file() -> PathBuf {
    home().join("falco-mixes.txt")
}

impl SaveStore {
    fn read() -> Result<Self, String> {
        let text = match std::fs::read_to_string(card_file()) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let mut lines = text.lines();
        let Some(first) = lines.next() else { return Ok(Self::default()) };
        let rest = first.strip_prefix("ToyBox2 ").ok_or("Unrecognized Toy Box save")?;
        let active_ck = rest.split_whitespace().next().and_then(|s| s.parse().ok()).filter(|&c| c < 26).ok_or("Invalid fighter in save")?;
        let mut st = Self { active_ck, ..Self::default() };
        for line in lines.filter(|l| !l.trim().is_empty()) {
            if let Some(p) = line.strip_prefix("preset\t") {
                let cols: Vec<&str> = p.splitn(4, '\t').collect();
                if let [ck_s, sl_s, t_s, name] = cols[..] {
                    if let (Some(ck), Some(sl), Some(t)) =
                        (ck_s.parse::<usize>().ok().filter(|&x| x < 26), sl_s.parse::<usize>().ok().filter(|&x| x < 4), decode_tune(t_s))
                    {
                        st.customs[ck * 4 + sl].push((name.to_string(), t));
                    }
                }
            } else if let Some(m) = line.strip_prefix("mix\t") {
                let mut cols = m.split('\t');
                let Some(ck) = cols.next().and_then(|s| s.parse::<usize>().ok()).filter(|&x| x < 26) else { continue };
                // the column was which of three mixes it is
                if cols.next() == Some("0") {
                    st.worn.insert(ck, std::array::from_fn(|_| cols.next().unwrap_or("").to_string()));
                }
            }
        }
        Ok(st)
    }

    fn write(&self) -> Result<(), String> {
        let mut out = format!("ToyBox2 {} 0\n", self.active_ck);
        for ck in 0..26 {
            for sl in 0..4 {
                for (name, tune) in &self.customs[ck * 4 + sl] {
                    out.push_str(&format!("preset\t{ck}\t{sl}\t{}\t{}\n", encode_tune(*tune), name.replace('\t', " ")));
                }
            }
        }
        let mut keys: Vec<_> = self.worn.keys().copied().collect();
        keys.sort_unstable();
        for ck in keys {
            let row = &self.worn[&ck];
            if row.iter().any(|s| !s.is_empty()) {
                out.push_str(&format!("mix\t{ck}\t0\t{}\n", row.join("\t")));
            }
        }
        crate::nucleus::queue::write_atomic(&card_file(), out.as_bytes()).map_err(|e| e.to_string())
    }
}

fn item_token(item: &Item) -> String {
    match &item.kind {
        Kind::Piece { have, .. } => TABLE.lines[have.outfit.line].key.to_string(),
        Kind::Move { token, .. } => token.clone(),
        Kind::Prop { id } => id.clone(),
        Kind::Assembly { index } => format!("asm:{index}"),
    }
}

/// The outfits that are installed, the ones the select's wardrobe page has too.
fn outfits(mods: &Path) -> Vec<Have> {
    super::installed(mods, &ModSet::load_with(mods, false, None)).0
}

/// The Nucleus posts with an outfit for this fighter that isn't installed.
fn missing(s: &Room) -> Vec<i64> {
    let lacks = |line| !s.have.iter().any(|h| (h.outfit.line, h.outfit.fighter) == (line, s.fk));
    let exists = |line| TABLE.outfits.iter().any(|o| (o.line, o.fighter) == (line, s.fk));
    TABLE.lines.iter().enumerate().filter(|&(i, l)| l.post > 0 && exists(i) && lacks(i)).map(|(_, l)| l.post).collect()
}

fn resolve_move_token(move_slot: usize, token: &str) -> Option<[GxColor; 3]> {
    if token.is_empty() {
        return None;
    }
    if let Some(hex) = token.strip_prefix("tune:") {
        return decode_tune(hex).map(tune_gx);
    }
    STARTER_MOVES[move_slot].iter().find(|(name, _)| *name == token).map(|(_, t)| tune_gx(*t))
}

/// The worn pieces as a skin of their own, as the select's wardrobe saves one: it is listed there with its portrait and stock
/// icon, and has a zip for Slippi.
fn make_skin(s: &Room, portrait: Option<Captured>) -> Result<String, String> {
    let row = snapshot_current_worn(s);
    let mix: Mix = std::array::from_fn(|i| TABLE.lines.iter().position(|l| l.key == row[i]));
    let mut closet = Closet::default();
    closet.have = s.have.clone();
    let mix = closet.held(s.fk, &mix);
    let cur_props = s.roster_props.get(&s.fk).map_or(&[][..], Vec::as_slice);
    let has_props = cur_props.iter().any(|p| p.visible);
    if mix == Mix::default() && !has_props {
        return Err("Wear a piece or place a prop first".into());
    }
    let _sys = melee_engine::arena::SysScope::enter();
    let disc = &mut melee_engine::host::Host::get().disc;
    if has_props {
        let pl = FIGHTERS[s.fk].pl;
        let dat_name = format!("Pl{pl}Nr.dat");
        let vanilla_dat = disc.read_vanilla(&dat_name).map_err(|_| format!("Missing vanilla {dat_name}"))?;
        let base_dat = if mix == Mix::default() {
            vanilla_dat.clone()
        } else {
            let mut outfit_bytes: [Option<Vec<u8>>; 5] = std::array::from_fn(|_| None);
            let pieces = closet.pieces(s.fk, &mix);
            let mut worn_ref: [Option<(&melee_modes::tu::wardrobe::Outfit, &[u8])>; 5] = [None; 5];
            if let Some((_, Costume::Pieces(have_slots))) = pieces.first() {
                for (i, h) in have_slots.iter().enumerate() {
                    if let Some(h) = h {
                        outfit_bytes[i] = Some(std::fs::read(&h.file).map_err(|e| format!("{}: {e}", h.file.display()))?);
                    }
                }
                for (i, h) in have_slots.iter().enumerate() {
                    if let (Some(h), Some(bytes)) = (h, &outfit_bytes[i]) {
                        worn_ref[i] = Some((h.outfit, bytes.as_slice()));
                    }
                }
            }
            super::build::build(&TABLE.fighters[s.fk], &vanilla_dat, &worn_ref, 0)?
        };
        let (baked_dat, budget) = props_bake::bake_props_into_dat(&vanilla_dat, &base_dat, s.fk, cur_props)?;
        let out_dir = if crate::agent_direct::agent_run() {
            s.mods.parent().unwrap_or(&s.mods).join("Skins")
        } else {
            crate::links::documents().unwrap_or_else(home).join("melee.rs").join("Skins")
        };
        let _ = std::fs::create_dir_all(&out_dir);
        let base_title = format!("{} ToyBox", cast_name(s.ck));
        let mut zip_path = out_dir.join(format!("{base_title}.zip"));
        for n in 2..=99 {
            if !zip_path.exists() {
                break;
            }
            zip_path = out_dir.join(format!("{base_title} {n}.zip"));
        }
        let mut members: Vec<(&str, &[u8])> = vec![(&dat_name, &baked_dat)];
        let csp_png = portrait.as_ref().and_then(|p| {
            let mut buf = Vec::new();
            let mut enc = png::Encoder::new(&mut buf, p.width, p.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().ok()?.write_image_data(&p.pixels()).ok()?;
            Some(buf)
        });
        if let Some(png_bytes) = csp_png.as_deref() {
            members.push(("csp.png", png_bytes));
        }
        let zip_bytes = crate::cosmetics_import::zip(&members);
        std::fs::write(&zip_path, zip_bytes).map_err(|e| e.to_string())?;
        let suffix = if budget.skipped_props > 0 {
            format!(" ({} skipped: 124 cap)", budget.skipped_props)
        } else {
            String::new()
        };
        return Ok(format!(
            "Slippi zip saved (+{} parts, {}/124){suffix}",
            budget.added_parts,
            budget.total_parts()
        ));
    }
    let job = Job { port: 0, made: Made { port: 0, fighter: s.fk, mix }, bodies: closet.pieces(s.fk, &mix), portrait };
    let skin = Shelf::default().make(&s.mods, &job, &mut |name| disc.read_vanilla(name).ok());
    crate::stage_looks::changed(&s.mods);
    skin.map(|(_, says)| says.unwrap_or_default())
}

/// The saved move effects, into the game.
fn effects(store: &SaveStore) {
    for ck in 0..26 {
        let Some(row) = store.worn.get(&ck) else { continue };
        let moves: [Option<[GxColor; 3]>; 4] = std::array::from_fn(|m| resolve_move_token(m, &row[SLOT_MOVES + m]));
        let styles = if matches!(ck, 2 | 20) { [moves[0], moves[3], moves[2]] } else { [None; 3] };
        let auras = std::array::from_fn(|m| if is_native_spacie(ck, m) { None } else { moves[m] });
        melee_engine::own_fx::toy_box(CK_TO_FK[ck], styles, auras);
    }
}

/// Missing outfits are on their way from Nucleus.
#[derive(Default)]
struct Fetch {
    feed: nucleus_page::Feed,
    /// How often the mods folder had been read.
    scans: u64,
    /// Frames since it began, and since the last post was done with.
    age: u32,
    idle: u32,
}

/// A new skin's portrait is being taken: its stand, the frames left to wait, and whether the picture was asked for.
struct Shoot {
    stand: Box<mnfigure::Stand>,
    frames: u8,
    asked: bool,
}

struct Actions {
    landing: Action,
    specials: [Action; 4],
    spacie_laser: Option<[Action; 3]>,
    spacie_shine: Option<[Action; 3]>,
}

struct Room {
    ck: usize,
    fk: usize,
    fighter_scale: f32,
    fighter_y: f32,
    saving: Option<Shoot>,
    getting: Option<Fetch>,
    bench: Bench,
    editor: Option<editor::Editor>,
    adjust: Option<adjust::Adjust>,
    hold: adjust::Hold,
    /// The body that props slide over.
    skin: Option<props::snap::Skin>,
    history: undo::History<Look>,
    roster_props: BTreeMap<usize, Vec<PropInstance>>,
    assemblies: Vec<Assembly>,
    roster_worn: HashMap<usize, [String; SAVED_COMPARTMENTS]>,
    mods: PathBuf,
    have: Vec<Have>,
    disc: HashMap<String, Vec<u8>>,
    shelf: Shelf,
    cam: *mut HSD_CObj,
    lights: *mut HSD_LObj,
    room: Tree,
    base: Tree,
    bases: [Tree; 9],
    ambient: Vec<Tree>,
    /// The star on the cupboard.
    finial: Option<Tree>,
    blaster_joints: [*mut HSD_Joint; 2], // [Falco, Fox]
    held_blasters: [Tree; 2],
    finish: Box<[u8]>,
    cupboard_tex: Box<[u8]>,
    move_tabs: Box<[u8]>,
    crt_tex: Box<[u8]>,
    shade: Box<[u8]>,
    plates: hud::Plates,
    toast: Option<(String, u8)>,
    open: Option<modal::Open>,
    hud: *mut HSD_CObj,
    retired_tex: Vec<(u8, Box<[u8]>)>,
    retired_figs: Vec<(u8, Rc<mnfigure::Figure>)>,
    glove: Tree,
    acts: Actions,
    demo: Option<Demo>,
    demo_tick: u16,
    muzzle_pos: [f32; 3],
    shot_origin: [f32; 3],
    shot_dir: [f32; 3],
    burst_y: f32,
    plain: Rc<mnfigure::Figure>,
    current: Rc<mnfigure::Figure>,
    fighter: Tree,
    /// What the fighter moves to, and the pieces `current` is made of: the worn ones, or one that is tried on.
    clip: *mut FigaTree,
    dressed: Outfit,
    compartments: [Vec<Item>; COMPARTMENTS],
    tray_models: Vec<(usize, Tree)>,
    tray_span: Range<usize>,
    tray_key: (usize, usize, usize),
    tray_pop: f32,
    slot: usize,
    /// The shelf that each piece of furniture was left at.
    last: [usize; 3],
    /// The hand is in the Wearing list, at this line.
    wearing: Option<usize>,
    cursors: [usize; COMPARTMENTS],
    worn: [Option<usize>; COMPARTMENTS],
    /// Frames since the hand moved, and whether the fighter tries on what it is at.
    rest: u8,
    trying: bool,
    angle: f32,
    zoom: f32,
    eye: [f32; 3],
    pulse: f32,
    frame: f32,
    /// 1 to 0 as new furniture comes in; 0 to 1 as it leaves for Adjust, and for the bench alone.
    arrive: f32,
    close: f32,
    bench_focus: f32,
    held: ((i32, i32), u32), // the main stick, as [`modal::stick_step`] keeps it
}

type Outfit = [Option<usize>; SLOT_MOVES];

unsafe fn try_model<T>(file: &CStr, name: &CStr) -> Option<*mut T> {
    let data = lbarchive::lbArchive_LoadArchive(file.as_ptr());
    if data.is_null() {
        return None;
    }
    let root = archive::HSD_ArchiveGetPublicAddress(data, name.as_ptr());
    (!root.is_null()).then(|| root.cast())
}

unsafe fn model<T>(file: &CStr, name: &CStr) -> *mut T {
    try_model(file, name).expect("required Toy Box disc model")
}

unsafe fn pose(tree: Tree, x: f32, y: f32, z: f32, size: f32, angle: f32) {
    hsd::HSD_JObjSetRotationY(tree, angle);
    hsd::HSD_JObjSetScale(tree, &Vec3 { x: size, y: size, z: size });
    hsd::HSD_JObjSetTranslate(tree, &Vec3 { x, y, z });
}

unsafe fn mark_dirty(j: Tree) {
    if !j.is_null() {
        if (*j).flags & JOBJ_USER_DEF_MTX as u32 == 0 {
            (*j).flags |= JOBJ_MTX_DIRTY as u32;
        }
        mark_dirty((*j).child);
        mark_dirty((*j).next);
    }
}

unsafe fn nth_joint(root: Tree, target: usize) -> Tree {
    unsafe fn walk(j: Tree, left: &mut usize) -> Tree {
        if j.is_null() {
            return null_mut();
        }
        if *left == 0 {
            return j;
        }
        *left -= 1;
        let hit = walk((*j).child, left);
        if !hit.is_null() { hit } else { walk((*j).next, left) }
    }
    let mut left = target;
    walk(root, &mut left)
}

fn ensure_disc_fighter(disc_cache: &mut HashMap<String, Vec<u8>>, fk: usize) {
    let pl = FIGHTERS[fk].pl;
    let aj_pl = if pl == "Nn" { "Pp" } else { pl };
    let needed = [format!("Pl{pl}Nr.dat"), format!("Pl{aj_pl}.dat"), format!("Pl{aj_pl}AJ.dat")];
    if needed.iter().all(|k| disc_cache.contains_key(k)) {
        return;
    }
    let host_disc = &mut melee_engine::Host::get().disc;
    for name in needed {
        if !disc_cache.contains_key(&name) {
            if let Ok(bytes) = host_disc.read_vanilla(&name) {
                disc_cache.insert(name, bytes);
            }
        }
    }
}

fn load_actions(ck: usize, fk: usize, disc: &HashMap<String, Vec<u8>>) -> Actions {
    let pl = FIGHTERS[fk].pl;
    let data = &disc[&format!("Pl{pl}.dat")];
    let clips = &disc[&format!("Pl{pl}AJ.dat")];
    let load = |id: u32| Action::load(data, clips, id).or_else(|_| Action::load(data, clips, 15)).unwrap();
    let ids = special_actions(ck);
    let spacie = matches!(ck, 2 | 20);
    Actions {
        landing: load(15),
        specials: [load(ids[0]), load(ids[1]), load(ids[2]), load(ids[3])],
        spacie_laser: spacie.then(|| [load(295), load(296), load(297)]),
        spacie_shine: spacie.then(|| [load(313), load(314), load(316)]),
    }
}

/// The fighter's body, and the size and height at which it stands on the dais: none taller than the room's camera holds.
unsafe fn measured(fk: usize, disc: &HashMap<String, Vec<u8>>, plain: &mnfigure::Figure) -> (Option<props::snap::Skin>, f32, f32) {
    let body = &plain.bodies[0];
    let Some(skin) = props::snap::Skin::read(fk, &disc[&format!("Pl{}Nr.dat", FIGHTERS[fk].pl)], &body.hidden) else { return (None, 0.7, 0.15) };
    let tree = body.stand(0.);
    let [low, high] = skin.posed(tree).bounds();
    jobj::HSD_JObjRemoveAll_ptr(tree);
    let size = (12.5 / (high[1] - low[1]).max(1.)).min(0.82);
    (Some(skin), size, 0.08 - low[1] * size)
}

fn stand_hidden(fk: usize, slot: Slot, key: &str, outfit: &melee_modes::tu::wardrobe::Outfit, plain_hidden: &[bool]) -> Vec<bool> {
    let f = &TABLE.fighters[fk];
    let mut hidden = vec![true; plain_hidden.len()];
    let has_new_for_slot = outfit.new.contains(&slot);
    for (p, &rest_hidden) in plain_hidden.iter().enumerate() {
        if rest_hidden {
            continue;
        }
        let claimed = outfit.with.iter().find(|&&(q, _)| q == p).map(|w| w.1);
        let owner = claimed.unwrap_or(f.parts[p].0);
        let show = if fk == 22 {
            match slot {
                Slot::Head | Slot::Back => false,
                Slot::Body => matches!(p, 4 | 6 | 8 | 9 | 10 | 20 | 21 | 22 | 23 | 24) && owner == Slot::Body,
                Slot::Legs => owner == Slot::Legs,
                Slot::Shoes => f.parts[p].0 == Slot::Shoes,
            }
        } else {
            match slot {
                Slot::Head | Slot::Back => !has_new_for_slot && owner == slot,
                _ => owner == slot,
            }
        };
        hidden[p] = !show;
    }
    let count = outfit.new.iter().filter(|&&s| s == slot).count();
    let mut seen = 0usize;
    for &part_slot in &outfit.new {
        if part_slot != slot {
            hidden.push(true);
            continue;
        }
        let skip = fk == 22
            && (slot == Slot::Head && key == "lanternkeepers" && seen + 1 == count
                || slot == Slot::Body && key == "heatwave" && matches!(seen, 1 | 2)
                || slot == Slot::Body && key == "overclocked" && matches!(seen, 3 | 4)
                || slot == Slot::Legs && key == "heatwave" && seen == 2);
        hidden.push(skip);
        seen += 1;
    }
    if hidden.iter().all(|&h| h) {
        for (p, &rest_hidden) in plain_hidden.iter().enumerate() {
            if !rest_hidden && f.parts[p].0 == slot {
                hidden[p] = false;
            }
        }
    }
    hidden
}

fn auto_bounds(fk: usize, line_idx: usize, slot: Slot) -> ([f32; 4], f32, f32) {
    let mut mix = Mix::default();
    mix[slot as usize] = Some(line_idx);
    if let Some(shot) = TABLE.shot(fk, &mix, Some(slot)) {
        let ymin = shot.at[1] - 0.26 * shot.half;
        let ymax = ymin + 1.20 * shot.half;
        let scale = (1.58 / shot.half.max(2.6)).clamp(0.16, 0.46);
        let angle = if slot == Slot::Back { 2.95 } else { 0.22 };
        ([shot.at[0], shot.at[2], ymin, ymax], scale, angle)
    } else {
        ([-0.4, 1.0, 2.0, 10.0], 0.34, 0.2)
    }
}

fn move_item_bounds(ck: usize, move_slot: usize) -> ([f32; 4], f32, f32) {
    if matches!(ck, 2 | 20) && move_slot == 0 {
        ([0.0, 0.35, -1.55, 0.65], 0.44, 0.62)
    } else if (matches!(ck, 2 | 20) && move_slot == 2) || move_slot == 2 {
        ([0.0, 0.0, 0.0, 2.75], 1.0, 0.0)
    } else {
        ([0.0, 0.0, -1.25, 1.25], 1.0, 0.0)
    }
}

unsafe fn load_compartments(
    ck: usize,
    fk: usize,
    mods: &Path,
    have: &[Have],
    disc: &HashMap<String, Vec<u8>>,
    shelf: &mut Shelf,
    bench: &Bench,
    assemblies: &[Assembly],
) -> Result<(Rc<mnfigure::Figure>, [Vec<Item>; COMPARTMENTS]), String> {
    let mut build = |costume| shelf.figure(mods, &[(fk, costume)], &mut |name| disc.get(name).cloned()).map(|f| f.figure());
    let plain = build(Costume::Pieces([None, None, None, None, None]))?;
    let plain_hidden = &plain.bodies[0].hidden;
    let mut loaded: HashMap<&'static str, (usize, Have, Rc<mnfigure::Figure>)> = HashMap::new();
    for (li, l) in TABLE.lines.iter().enumerate() {
        let Some(have) = have.iter().find(|h| (h.outfit.line, h.outfit.fighter) == (li, fk)).cloned() else { continue };
        if let Ok(fig) = build(Costume::Pieces(std::array::from_fn(|_| Some(have.clone())))) {
            loaded.insert(l.key, (li, have, fig));
        }
    }
    let mut compartments: [Vec<Item>; COMPARTMENTS] = std::array::from_fn(|_| Vec::new());
    if fk == 22 {
        for spec in FALCO_PIECES {
            let Some((_, have, fig)) = loaded.get(spec.key) else { continue };
            if !have.outfit.slots.contains(&spec.slot) {
                continue;
            }
            let hidden = stand_hidden(fk, spec.slot, spec.key, have.outfit, plain_hidden);
            compartments[spec.slot as usize].push(Item {
                name: spec.name.to_string(),
                kind: Kind::Piece { have: have.clone(), figure: fig.clone(), hidden },
                box4: spec.box4,
                scale: spec.scale,
                angle: spec.angle,
            });
        }
    }
    for l in &TABLE.lines {
        let Some((li, have, fig)) = loaded.get(l.key) else { continue };
        for &slot in &have.outfit.slots {
            let already =
                compartments[slot as usize].iter().any(|it| matches!(&it.kind, Kind::Piece { have: h, .. } if std::ptr::eq(h.outfit, have.outfit)));
            if already {
                continue;
            }
            let (box4, scale, angle) = auto_bounds(fk, *li, slot);
            let hidden = stand_hidden(fk, slot, l.key, have.outfit, plain_hidden);
            compartments[slot as usize].push(Item {
                name: format!("{} {}", l.name, slot.name()),
                kind: Kind::Piece { have: have.clone(), figure: fig.clone(), hidden },
                box4,
                scale,
                angle,
            });
        }
    }
    for m in 0..4 {
        let slot = SLOT_MOVES + m;
        let (box4, scale, angle) = move_item_bounds(ck, m);
        for (name, tune) in STARTER_MOVES[m] {
            compartments[slot].push(Item {
                name: name.to_string(),
                kind: Kind::Move {
                    pal: tune_palette(tune),
                    gx: tune_gx(tune),
                    tune: Some(tune),
                    token: name.to_string(),
                },
                box4,
                scale,
                angle,
            });
        }
        for (cname, tune) in bench.customs_for(ck, m) {
            compartments[slot].push(Item {
                name: cname.clone(),
                kind: Kind::Move {
                    pal: tune_palette(*tune),
                    gx: tune_gx(*tune),
                    tune: Some(*tune),
                    token: format!("tune:{}", encode_tune(*tune)),
                },
                box4,
                scale,
                angle,
            });
        }
    }
    for def in props::registry::all() {
        let bucket = match def.category {
            props::model::PropCategory::MeleeItem => SLOT_MELEE_PROPS,
            props::model::PropCategory::Primitive => SLOT_SHAPES,
            _ => SLOT_PROPS,
        };
        compartments[bucket].push(prop_item(def.name.to_string(), Kind::Prop { id: def.id.to_string() }));
    }
    let own = props::glb_import::list_summaries().into_iter();
    compartments[SLOT_PROPS].extend(own.map(|p| prop_item(p.name, Kind::Prop { id: p.id })));
    fill_sets(&mut compartments[SLOT_SETS], assemblies);
    Ok((plain, compartments))
}

fn load_all_assemblies() -> Vec<Assembly> {
    let mut list = props::assembly::builtin_assemblies();
    match props::assembly::read_assemblies_file(&assemblies_file()) {
        Ok(custom) => list.extend(custom),
        Err(e) => eprintln!("Toy Box assemblies: {e}"),
    }
    list
}

/// The sets changed: into their file, and onto their shelf.
unsafe fn sets_changed(s: &mut Room) -> Result<(), String> {
    fill_sets(&mut s.compartments[SLOT_SETS], &s.assemblies);
    s.cursors[SLOT_SETS] = s.cursors[SLOT_SETS].min(s.assemblies.len().saturating_sub(1));
    props::assembly::write_assemblies_file(&assemblies_file(), &s.assemblies)
}

fn fill_sets(shelf: &mut Vec<Item>, sets: &[Assembly]) {
    *shelf = sets.iter().enumerate().map(|(index, a)| prop_item(a.name.clone(), Kind::Assembly { index })).collect();
}

fn prop_item(name: String, kind: Kind) -> Item {
    Item { name, kind, box4: [0.0, 0.0, -0.6, 0.6], scale: 1.0, angle: 0.35 }
}

/// What the fighter wears, as a set of its own.
unsafe fn save_set(s: &mut Room) -> Result<String, String> {
    if placed(s).is_empty() {
        return Err("Put a prop on first".into());
    }
    let count = s.assemblies.iter().filter(|a| !a.builtin).count() + 1;
    let set = Assembly { name: format!("{} Set #{count}", cast_name(s.ck)), props: props::assembly::normalize_props(placed(s)), builtin: false };
    let says = format!("Saved {}", set.name);
    mark(s, None);
    s.assemblies.push(set);
    sets_changed(s).map(|()| says)
}

fn copy_share_code(name: &str, list: &[PropInstance]) -> Result<String, String> {
    if list.is_empty() {
        return Err("No props to copy".into());
    }
    clipboard::set_text(&props::assembly::encode_share_code(name, list))?;
    Ok(format!("Copied {name} ({} props)", list.len()))
}

unsafe fn paste_share_code(s: &mut Room) -> Result<String, String> {
    let (name, props) = props::assembly::decode_share_code(&clipboard::get_text()?)?;
    let set = Assembly { name: name.clone(), props, builtin: false };
    let was = look(s);
    props::assembly::spawn_assembly(worn_props(s), &set)?;
    s.history.mark(was, None);
    if !s.assemblies.contains(&set) {
        s.assemblies.push(set);
        sets_changed(s)?;
    }
    autosave(s);
    Ok(format!("Put on {name}"))
}

fn retire_tex(list: &mut Vec<(u8, Box<[u8]>)>, old: Box<[u8]>) {
    if !old.is_empty() {
        list.push((8, old));
    }
}

fn refresh_crt(s: &mut Room) {
    let at = if s.slot == SLOT_MOVES + s.bench.slot { Some(s.cursors[s.slot]) } else { s.worn[SLOT_MOVES + s.bench.slot] };
    let name = at.and_then(|i| s.compartments[SLOT_MOVES + s.bench.slot].get(i)).map(|it| it.name.as_str());
    let next = s.bench.paint_crt(s.ck, name, s.editor.as_ref());
    let old = std::mem::replace(&mut s.crt_tex, next);
    retire_tex(&mut s.retired_tex, old);
}

/// The bench shows the move that the hand is at.
fn sync_bench(s: &mut Room) {
    if (SLOT_MOVES..SLOT_PROPS).contains(&s.slot) {
        let item = s.compartments[s.slot].get(s.cursors[s.slot]).cloned();
        s.bench.sync_from_slot(s.ck, s.slot - SLOT_MOVES, item.as_ref());
        refresh_crt(s);
    }
}

fn toast(s: &mut Room, text: String) {
    s.toast = Some((text, 114));
}

/// The props on the fighter.
fn placed(s: &Room) -> &[PropInstance] {
    s.roster_props.get(&s.fk).map_or(&[], Vec::as_slice)
}

fn worn_props(s: &mut Room) -> &mut Vec<PropInstance> {
    s.roster_props.entry(s.fk).or_default()
}

/// What undo brings back: everything that one fighter wears, and the saved sets.
#[derive(Clone, PartialEq)]
struct Look {
    worn: [String; SAVED_COMPARTMENTS],
    props: Vec<PropInstance>,
    sets: Vec<Assembly>,
}

fn look(s: &Room) -> Look {
    Look { worn: snapshot_current_worn(s), props: placed(s).to_vec(), sets: s.assemblies.clone() }
}

/// Before a change. A visit to Adjust is one step as a whole, which [`adjust::close`] marks.
fn mark(s: &mut Room, row: Option<usize>) {
    if s.adjust.is_none() {
        let was = look(s);
        s.history.mark(was, row);
    }
}

unsafe fn bring_back(s: &mut Room, l: Look) {
    s.worn = worn_from(s, &l.worn);
    *worn_props(s) = l.props;
    if l.sets != s.assemblies {
        s.assemblies = l.sets;
        if let Err(e) = sets_changed(s) {
            eprintln!("Toy Box sets: not saved: {e}");
        }
    }
    s.trying = false;
    autosave(s);
}

unsafe fn undo_step(s: &mut Room) {
    if !adjust::undo(s) {
        let now = look(s);
        let Some(was) = s.history.undo(now) else {
            hsd::sfxBack();
            return toast(s, "Nothing to undo".into());
        };
        s.adjust = None;
        bring_back(s, was);
    }
    hsd::sfxBack();
    // a menu about a prop that is gone has nothing to say
    if let Some(modal::Open { menu: modal::Menu::Prop(id) | modal::Menu::Numbers(id), .. }) = s.open {
        if adjust::find(placed(s), id).is_none() {
            s.open = None;
        }
    }
    toast(s, "Undone".into());
}

/// A line of the Wearing list.
struct Worn {
    name: String,
    color: u32,
    hidden: bool,
    what: What,
}

#[derive(Clone, Copy)]
enum What {
    Shelf(usize),
    Prop(u32),
}

fn wearing(s: &Room) -> Vec<Worn> {
    let item = |slot: usize| {
        let item = s.compartments[slot].get(s.worn[slot]?)?;
        Some(Worn { name: item.name.clone(), color: if slot < SLOT_MOVES { 0xff7a5cff } else { 0x4fe0ffff }, hidden: false, what: What::Shelf(slot) })
    };
    let prop = |p: &PropInstance| Worn { name: adjust::name(&p.prop), color: 0x7ff0b8ff, hidden: !p.visible, what: What::Prop(p.id) };
    (0..SLOT_PROPS).filter_map(item).chain(placed(s).iter().map(prop)).collect()
}

fn refresh_move_tabs(s: &mut Room) {
    let next = paint_move_tabs(s.ck);
    let old = std::mem::replace(&mut s.move_tabs, next);
    retire_tex(&mut s.retired_tex, old);
}

fn snapshot_current_worn(s: &Room) -> [String; SAVED_COMPARTMENTS] {
    std::array::from_fn(|i| s.worn[i].and_then(|idx| s.compartments[i].get(idx)).map_or_else(String::new, item_token))
}

/// Where the saved pieces and moves are on their shelves.
fn worn_from(s: &mut Room, tokens: &[String; SAVED_COMPARTMENTS]) -> [Option<usize>; COMPARTMENTS] {
    let mut worn = [None; COMPARTMENTS];
    for (i, tok) in tokens.iter().enumerate() {
        if tok.is_empty() {
            continue;
        }
        if let Some(pos) = s.compartments[i].iter().position(|it| item_token(it) == *tok) {
            worn[i] = Some(pos);
        } else if i >= SLOT_MOVES {
            if let Some(hex) = tok.strip_prefix("tune:") {
                if let Some(tune) = decode_tune(hex) {
                    let m = i - SLOT_MOVES;
                    let (_, cname) = s.bench.add_or_update_custom(s.ck, m, tune);
                    let (box4, scale, angle) = move_item_bounds(s.ck, m);
                    s.compartments[i].push(Item {
                        name: cname,
                        kind: Kind::Move { pal: tune_palette(tune), gx: tune_gx(tune), tune: Some(tune), token: tok.clone() },
                        box4,
                        scale,
                        angle,
                    });
                    worn[i] = Some(s.compartments[i].len() - 1);
                }
            }
        }
    }
    worn
}

unsafe fn apply_saved_tokens(s: &mut Room, tokens: &[String; SAVED_COMPARTMENTS]) {
    s.worn = worn_from(s, tokens);
    s.cursors = s.worn.map(|w| w.unwrap_or(0));
}

unsafe fn switch_fighter(s: &mut Room, next_ck: usize) {
    adjust::close(s);
    s.roster_worn.insert(s.ck, snapshot_current_worn(s));
    load_fighter(s, next_ck);
    autosave(s);
}

unsafe fn load_fighter(s: &mut Room, next_ck: usize) {
    for it in s.compartments.iter().flatten() {
        if let Kind::Piece { figure, .. } = &it.kind {
            s.retired_figs.push((8, figure.clone()));
        }
    }
    s.retired_figs.push((8, s.plain.clone()));
    s.retired_figs.push((8, s.current.clone()));

    s.ck = next_ck;
    s.fk = CK_TO_FK[next_ck];
    ensure_disc_fighter(&mut s.disc, s.fk);
    s.acts = load_actions(s.ck, s.fk, &s.disc);
    let (plain, compartments) = match load_compartments(s.ck, s.fk, &s.mods, &s.have, &s.disc, &mut s.shelf, &s.bench, &s.assemblies) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("Toy Box: could not load {}: {e}", cast_name(s.ck));
            return leave();
        }
    };
    (s.skin, s.fighter_scale, s.fighter_y) = measured(s.fk, &s.disc, &plain);
    s.plain = plain.clone();
    s.current = plain;
    s.compartments = compartments;
    s.worn = [None; COMPARTMENTS];
    s.cursors = [0; COMPARTMENTS];
    s.adjust = None;
    s.wearing = None;
    s.history = Default::default();
    s.dressed = [None; SLOT_MOVES];
    if let Some(tokens) = s.roster_worn.get(&s.ck).cloned() {
        apply_saved_tokens(s, &tokens);
    }
    start_demo(s, None);
    refresh_move_tabs(s);
    s.tray_key = NO_TRAY;
    go_to(s, s.slot);
}

const NO_TRAY: (usize, usize, usize) = (usize::MAX, usize::MAX, usize::MAX);

/// The hand goes to a shelf, or to the next one with something on it.
unsafe fn go_to(s: &mut Room, slot: usize) {
    let shelves = &FURNITURE[furniture(slot)].1;
    let next = (slot..shelves.end).chain(shelves.start..slot).find(|&i| !s.compartments[i].is_empty()).unwrap_or(SLOT_MOVES);
    if furniture(next) != furniture(s.slot) {
        s.arrive = 1.;
    }
    s.slot = next;
    s.last[furniture(next)] = next;
    s.tray_pop = 1.;
    moved(s);
}

/// The hand is at another thing, which the fighter tries on.
unsafe fn moved(s: &mut Room) {
    s.wearing = None;
    s.rest = 0;
    s.trying = true;
    sync_tray(s);
    sync_bench(s);
}

/// What the fighters wear is kept as it changes: there is nothing to lose by leaving.
fn autosave(s: &mut Room) {
    s.roster_props.retain(|_, v| !v.is_empty());
    s.roster_worn.insert(s.ck, snapshot_current_worn(s));
    let store = SaveStore { active_ck: s.ck, customs: s.bench.customs.clone(), worn: s.roster_worn.clone() };
    if let Err(e) = store.write() {
        eprintln!("Toy Box: not saved: {e}");
    }
    effects(&store);
    if let Err(e) = props::save::write_file(&props_file(), &s.roster_props) {
        eprintln!("Toy Box props: not saved: {e}");
    }
    props::load_toy_box_store(&s.roster_props);
}

unsafe extern "C" fn enter(_: *mut c_void) {
    let _ = std::fs::create_dir_all(home());
    let _ = std::fs::create_dir_all(custom_props_dir());
    let _ = reload_custom_props();
    melee_gx::own_fx::cards::set_home(home());
    let room = jobj::HSD_JObjLoadJoint(model(c"TyMnDisp.usd", c"ToyDspBg_Top_joint"));
    let table = (*(*room).child).next;
    hsd::HSD_JObjSetScaleX(table, 1.85);
    let stand = model(c"TyStandD.dat", c"ToyDspStand_Top_joint");
    // Upgrade the fighter's main display turntable to Melee's high-detail Trophy Stand (`TyStand.dat`).
    let base = if let Some(hi_stand) = try_model(c"TyStand.dat", c"ToyStandModel_TopN_joint") {
        let b = jobj::HSD_JObjLoadJoint(hi_stand);
        pose(b, HOME, 0.14, 2.0, 0.80, 0.0);
        b
    } else {
        let b = jobj::HSD_JObjLoadJoint(stand);
        pose(b, HOME, 0.18, 2., 1.30, 0.);
        b
    };
    let bases = SPOTS.map(|_| jobj::HSD_JObjLoadJoint(stand));
    // Melee's items on the table around the furniture, in the picture of the room's one camera
    let ambient_specs: [(&CStr, &CStr, [f32; 3], f32, f32); 5] = [
        (c"TyBox.dat", c"ToyBoxModel_TopN_joint", [-16.4, -2.01, -6.6], 0.44, 0.28),
        (c"TyDosei.dat", c"ToyDoseisanModel_TopN_joint", [-16.2, 4.62, -6.4], 0.24, 0.45),
        (c"TyBaritm.dat", c"ToyBarrelitemModel_TopN_joint", [-14.6, -1.14, -2.6], 0.25, -0.35),
        (c"TyCupsul.dat", c"ToyCapsuleModel_TopN_joint", [-11.6, -1.47, 4.4], 0.20, 0.65),
        (c"TyMsBall.dat", c"ToyMonsterballModel_TopN_joint", [-1.9, -1.16, 6.4], 0.22, -0.40),
    ];
    let item = |file, sym| try_model(file, sym).map(|j| jobj::HSD_JObjLoadJoint(j));
    let ambient = ambient_specs.into_iter().filter_map(|(file, sym, [x, y, z], size, angle)| {
        let tree = item(file, sym)?;
        pose(tree, x, y, z, size, angle);
        Some(tree)
    }).collect();
    let finial = item(c"TyStar.dat", c"ToyStarModel_TopN_joint");
    let fc_ft = model::<ftData>(c"PlFc.dat", c"ftDataFalco");
    let fx_ft = model::<ftData>(c"PlFx.dat", c"ftDataFox");
    let blaster_joints = [
        (*(*(*(*fc_ft).x48_items.add(1)).article).x10_modelDesc).x0_joint,
        (*(*(*(*fx_ft).x48_items.add(1)).article).x10_modelDesc).x0_joint,
    ];
    let held_blasters = blaster_joints.map(|bj| {
        let hb = jobj::HSD_JObjLoadJoint(bj);
        (*(*hb).child).flags |= JOBJ_USER_DEF_MTX as u32;
        hb
    });

    let store = SaveStore::read().unwrap_or_default();
    let roster_props = props::save::read_file(&props_file()).unwrap_or_default();
    let assemblies = load_all_assemblies();
    props::load_toy_box_store(&roster_props);
    let ck = store.active_ck;
    let fk = CK_TO_FK[ck];
    let mut disc = HashMap::new();
    ensure_disc_fighter(&mut disc, fk);
    let acts = load_actions(ck, fk, &disc);
    let mut bench = Bench::default();
    bench.customs = store.customs;

    let mods = crate::skin_store::player_mods_dir().unwrap_or_default();
    let have = outfits(&mods);
    let mut shelf = Shelf::default();
    let (plain, compartments) = match load_compartments(ck, fk, &mods, &have, &disc, &mut shelf, &bench, &assemblies) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("Toy Box: could not load outfits: {error}");
            return leave();
        }
    };
    let (skin, fighter_scale, fighter_y) = measured(fk, &disc, &plain);
    let fighter = plain.bodies[0].stand(0.);
    ink(fk, fighter);
    let current = plain.clone();
    let css = model::<mncharsel::MnSelectChrDataTable>(c"MnSlChr.usd", c"MnSelectChrDataTable");
    let glove = mncharsel::glove(&(*css).models.hand, 0.);
    let cam = cobj::HSD_CObjAlloc();
    cobj::HSD_CObjSetViewport(cam, &_HSD_RectS16 { xmin: 0, xmax: 640, ymin: 0, ymax: 480 });
    cobj::HSD_CObjSetScissor(cam, &_Scissor { left: 0, right: 640, top: 0, bottom: 480 });
    cobj::HSD_CObjSetNear(cam, 0.5);
    cobj::HSD_CObjSetFar(cam, 1600.0);
    cobj::HSD_CObjSetPerspective(cam, FOV, 4.0 / 3.0);
    let hud = cobj::HSD_CObjAlloc();
    cobj::HSD_CObjSetViewport(hud, &_HSD_RectS16 { xmin: 0, xmax: 640, ymin: 0, ymax: 480 });
    cobj::HSD_CObjSetScissor(hud, &_Scissor { left: 0, right: 640, top: 0, bottom: 480 });
    cobj::HSD_CObjSetNear(hud, 0.);
    cobj::HSD_CObjSetFar(hud, 2.);
    cobj::HSD_CObjSetOrtho(hud, 0., -480., 0., 640.);
    cobj_world::HSD_CObjSetInterest(hud, &mut Vec3 { x: 0., y: 0., z: 0. });
    cobj_world::HSD_CObjSetEyePosition(hud, &mut Vec3 { x: 0., y: 0., z: 1. });
    let lamp = mnfigure::light(LOBJ_INFINITE | LOBJ_DIFFUSE | LOBJ_SPECULAR, 0xdc, null_mut());
    lobj::HSD_LObjSetPosition(lamp, &Vec3 { x: -5., y: 8., z: 7. });
    let lights = mnfigure::light(LOBJ_AMBIENT | LOBJ_DIFFUSE, 0xcc, lamp);
    let g = gobj_native::GObj_Create(1, 2, 0);
    gobj_native::HSD_GObjObject_80390A70(g, gobj_native::HSD_GObj_CameraKind, cam.cast());
    let mut state = Box::new(Room {
        ck,
        fk,
        fighter_scale,
        fighter_y,
        saving: None,
        getting: None,
        bench,
        editor: None,
        adjust: None,
        hold: adjust::Hold::Slide,
        skin,
        history: Default::default(),
        roster_props,
        assemblies,
        roster_worn: store.worn,
        mods,
        have,
        disc,
        shelf,
        cam,
        lights,
        room,
        base,
        bases,
        ambient,
        finial,
        blaster_joints,
        held_blasters,
        finish: finish(),
        cupboard_tex: cupboard::paint_texture(),
        move_tabs: paint_move_tabs(ck),
        crt_tex: Box::new([]),
        shade: hud::paint_shade(),
        plates: Default::default(),
        toast: None,
        open: None,
        hud,
        retired_tex: Vec::new(),
        retired_figs: Vec::new(),
        glove,
        acts,
        demo: None,
        demo_tick: 0,
        muzzle_pos: [HOME + 2.5, 7.2, 4.5],
        shot_origin: [HOME + 2.5, 7.2, 4.5],
        shot_dir: [0.7, 0., 0.7],
        burst_y: 8.2,
        plain,
        current,
        fighter,
        clip: null_mut(),
        dressed: [None; SLOT_MOVES],
        compartments,
        tray_models: Vec::new(),
        tray_span: 0..0,
        tray_key: NO_TRAY,
        tray_pop: 0.,
        slot: 0,
        last: FURNITURE.map(|f| f.1.start),
        wearing: None,
        cursors: [0; COMPARTMENTS],
        worn: [None; COMPARTMENTS],
        rest: 0,
        trying: false,
        angle: 0.12,
        zoom: 0.,
        eye: [3.7, 14.4, 40.],
        pulse: 0.,
        frame: 0.,
        arrive: 0.,
        close: 0.,
        bench_focus: 0.,
        held: ((0, 0), 0),
    });
    if let Some(tokens) = state.roster_worn.get(&ck).cloned() {
        apply_saved_tokens(&mut state, &tokens);
    }
    start_demo(&mut state, None);
    go_to(&mut state, 0);
    state.arrive = 0.;
    refresh_crt(&mut state);
    if !missing(&state).is_empty() {
        toast(&mut state, "START: Get more outfits".into());
    }
    gobjuserdata::GObj_InitUserData(g, 0, Some(free), Box::into_raw(state).cast());
    gobjproc::HSD_GObj_SetupProc(g, Some(step), 0);
    gobjgxlink::GObj_SetupGXLinkMaxSorted(g, Some(draw), 0);
}

unsafe extern "C" fn free(p: *mut c_void) {
    let mut s = Box::from_raw(p.cast::<Room>());
    if let Some(mut shoot) = s.saving.take() {
        shoot.stand.free();
    }
    if let Some(h) = nucleus_page::host().filter(|_| s.getting.is_some()) {
        (h.close)(); // the downloads go on
    }
    for (_, tree) in s.tray_models.drain(..) {
        jobj::HSD_JObjRemoveAll_ptr(tree);
    }
    for tree in s.ambient.drain(..).chain(s.finial) {
        jobj::HSD_JObjRemoveAll_ptr(tree);
    }
    for hb in s.held_blasters {
        jobj::HSD_JObjRemoveAll_ptr(hb);
    }
    let plates = s.plates.iter().map(|p| &p.pixels);
    for buf in [&s.finish, &s.cupboard_tex, &s.move_tabs, &s.crt_tex, &s.shade].into_iter().chain(plates) {
        if !buf.is_empty() {
            melee_engine::gxbridge::unregister_host_range(buf.as_ptr(), buf.len());
        }
    }
    for (_, old) in s.retired_tex.drain(..) {
        melee_engine::gxbridge::unregister_host_range(old.as_ptr(), old.len());
    }
}

fn blaster_idx(ck: usize) -> Option<usize> {
    match ck {
        20 => Some(0),
        2 => Some(1),
        _ => None,
    }
}

unsafe fn sync_tray(s: &mut Room) {
    let cursor = s.cursors[s.slot];
    let page = cursor / 9;
    if s.tray_key == (s.ck, s.slot, page) {
        return;
    }
    for (_, tree) in s.tray_models.drain(..) {
        jobj::HSD_JObjRemoveAll_ptr(tree);
    }
    s.tray_key = (s.ck, s.slot, page);
    let items = &s.compartments[s.slot];
    let start = page * 9;
    let end = (start + 9).min(items.len());
    s.tray_span = start..end;
    for idx in start..end {
        match &items[idx].kind {
            Kind::Piece { figure, hidden, .. } => {
                let body = &figure.bodies[0];
                let tree = mnfigure::Body { joint: body.joint, idle: body.idle, hidden: hidden.clone() }.stand(0.);
                s.tray_models.push((idx, tree));
            }
            Kind::Move { .. } if s.slot == SLOT_MOVES && blaster_idx(s.ck).is_some() => {
                let bj = s.blaster_joints[blaster_idx(s.ck).unwrap()];
                s.tray_models.push((idx, jobj::HSD_JObjLoadJoint(bj)));
            }
            Kind::Move { .. } => {}
            Kind::Prop { .. } | Kind::Assembly { .. } => {}
        }
    }
}

/// A special's colours: the bench's while it is tuned, those of the one the hand is at, or the worn one's.
fn move_colors_for(s: &Room, move_slot: usize) -> (Palette, [GxColor; 3]) {
    if s.bench.editing && s.bench.slot == move_slot {
        return (tune_palette(s.bench.live), tune_gx(s.bench.live));
    }
    let slot = SLOT_MOVES + move_slot;
    let at = if s.slot == slot && s.trying { Some(s.cursors[slot]) } else { s.worn[slot] };
    if let Some(Item { kind: Kind::Move { pal, gx, .. }, .. }) = at.and_then(|i| s.compartments[slot].get(i)) {
        return (*pal, *gx);
    }
    let pal = DEFAULT_MOVES[move_slot];
    let gx = pal.map(|[r, g, b]| GxColor::new(r, g, b, 255));
    (pal, gx)
}

fn move_demo_for(s: &Room, move_slot: usize) -> Demo {
    let (pal, mut gx) = move_colors_for(s, move_slot);
    if is_native_spacie(s.ck, move_slot) {
        match move_slot {
            0 => {
                if gx[0].a == 255 {
                    gx = [GxColor::new(pal[1][0], pal[1][1], pal[1][2], 255); 3];
                }
                Demo::Laser(pal, gx)
            }
            2 => Demo::Fire(pal, gx),
            _ => Demo::Shine(pal, gx),
        }
    } else {
        Demo::Aura(move_slot, pal, gx)
    }
}

/// Mr. Game & Watch's model is white on the disc: the game paints every material when he loads (ftMaterial_800BFB4C).
unsafe fn ink(fk: usize, mut joint: Tree) {
    if fk != Ft_Kind_GameWatch as usize {
        return;
    }
    while !joint.is_null() {
        let mut d = (*joint).u.dobj;
        while !d.is_null() {
            if !(*d).mobj.is_null() && !(*(*d).mobj).mat.is_null() {
                (*(*(*d).mobj).mat).diffuse = GXColor { r: 18, g: 18, b: 22, a: 255 };
            }
            d = (*d).next;
        }
        ink(fk, (*joint).child);
        joint = (*joint).next;
    }
}

unsafe fn set_clip(s: &mut Room, tree: *mut FigaTree) {
    jobj::HSD_JObjRemoveAll_ptr(s.fighter);
    let body = &s.current.bodies[0];
    s.fighter = mnfigure::Body { joint: body.joint, idle: tree, hidden: body.hidden.clone() }.stand(0.);
    ink(s.fk, s.fighter);
    s.clip = tree;
    s.frame = 0.;
}

unsafe fn start_demo(s: &mut Room, demo: Option<Demo>) {
    s.demo = demo;
    s.demo_tick = 0;
    let tree = match demo {
        None => s.current.bodies[0].idle,
        Some(Demo::Landing) => s.acts.landing.tree,
        Some(Demo::Laser(..)) => s.acts.spacie_laser.as_ref().map_or(s.acts.specials[0].tree, |a| a[0].tree),
        Some(Demo::Shine(..)) => s.acts.spacie_shine.as_ref().map_or(s.acts.specials[3].tree, |a| a[0].tree),
        Some(Demo::Fire(..)) => s.acts.specials[2].tree,
        Some(Demo::Aura(m, ..)) => s.acts.specials[m].tree,
    };
    set_clip(s, tree);
}

/// Put pieces on the stand's fighter, who goes on with what they were doing.
unsafe fn dress(s: &mut Room, on: Outfit) -> bool {
    if on == s.dressed {
        return true;
    }
    let pieces: [Option<Have>; SLOT_MOVES] = std::array::from_fn(|i| match &s.compartments[i].get(on[i]?)?.kind {
        Kind::Piece { have, .. } => Some(have.clone()),
        _ => None,
    });
    let next = if pieces.iter().all(Option::is_none) {
        s.plain.clone()
    } else {
        match s.shelf.figure(&s.mods, &[(s.fk, Costume::Pieces(pieces))], &mut |name| s.disc.get(name).cloned()) {
            Ok(f) => f.figure(),
            Err(e) => {
                eprintln!("Toy Box: {e}");
                return false;
            }
        }
    };
    s.dressed = on;
    let old = std::mem::replace(&mut s.current, next);
    s.retired_figs.push((8, old));
    let frame = s.frame;
    set_clip(s, if s.demo.is_none() { s.current.bodies[0].idle } else { s.clip });
    HSD_JObjReqAnimAll(s.fighter, frame);
    s.frame = frame;
    true
}

fn worn_outfit(s: &Room) -> Outfit {
    std::array::from_fn(|i| s.worn[i])
}

/// The fighter has on what is worn, and tries on what the hand has come to rest at.
unsafe fn try_on(s: &mut Room) {
    let at_shelf = s.trying && s.wearing.is_none() && s.adjust.is_none() && !s.bench.editing;
    s.rest = s.rest.saturating_add(1);
    let mut on = worn_outfit(s);
    if at_shelf && s.slot < SLOT_MOVES {
        // passing over a shelf makes nothing
        if s.rest < 6 {
            return;
        }
        on[s.slot] = Some(s.cursors[s.slot]);
    }
    if !dress(s, on) {
        s.trying = false;
    }
    if at_shelf && s.rest == 30 && (SLOT_MOVES..SLOT_PROPS).contains(&s.slot) && s.demo.is_none() {
        let demo = move_demo_for(s, s.slot - SLOT_MOVES);
        start_demo(s, Some(demo));
    }
}

/// Wear an outfit, as one step.
unsafe fn wear(s: &mut Room, on: Outfit, says: String) {
    if !dress(s, on) {
        hsd::sfxBack();
        return toast(s, "Those pieces do not go together".into());
    }
    mark(s, None);
    s.worn[..SLOT_MOVES].copy_from_slice(&on);
    s.trying = false;
    mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
    autosave(s);
    toast(s, says);
}

/// A on a shelf: put the thing on, or take it off again.
unsafe fn equip(s: &mut Room) {
    let (slot, at) = (s.slot, s.cursors[s.slot]);
    let Some(name) = s.compartments[slot].get(at).map(|it| it.name.clone()) else { return };
    if slot >= SLOT_PROPS {
        return match modal::put_on(s, false) {
            Ok(Some(id)) => adjust::enter(s, id, true),
            Ok(None) => {}
            Err(e) => modal::note(s, Err(e)),
        };
    }
    let on = s.worn[slot] != Some(at);
    let choice = on.then_some(at);
    let says = format!("{} {name}", if !on { "Took off" } else if slot < SLOT_MOVES { "Wearing" } else { "Using" });
    if slot < SLOT_MOVES {
        let mut outfit = worn_outfit(s);
        outfit[slot] = choice;
        wear(s, outfit, says);
        if on && s.worn[slot] == choice {
            s.burst_y = [9.8, 7.6, 7.0, 4.0, 1.9][slot];
            start_demo(s, Some(Demo::Landing));
        }
    } else {
        mark(s, None);
        s.worn[slot] = choice;
        s.trying = on;
        mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
        autosave(s);
        toast(s, says);
        if on {
            let demo = move_demo_for(s, slot - SLOT_MOVES);
            start_demo(s, Some(demo));
        }
    }
}

unsafe extern "C" fn step(g: *mut HSD_GObj) {
    let s = &mut *(*g).user_data.cast::<Room>();
    s.retired_tex.retain_mut(|(t, bytes)| {
        *t -= 1;
        if *t == 0 {
            melee_engine::gxbridge::unregister_host_range(bytes.as_ptr(), bytes.len());
            false
        } else {
            true
        }
    });
    s.retired_figs.retain_mut(|(t, _)| {
        *t -= 1;
        *t > 0
    });
    if let Some((_, left)) = &mut s.toast {
        *left -= 1;
        if *left == 0 {
            s.toast = None;
        }
    }
    if let Some(pad) = controller::HSD_PadCopyStatus.into_iter().find(|p| p.err == 0) {
        if s.saving.is_none() {
            controls(s, pad);
        }
    }
    shoot(s);
    fetch(s);
    if s.saving.is_none() {
        try_on(s);
    }
    hud::repaint(s);
    if s.bench.editing && s.demo.is_none() {
        let d = move_demo_for(s, s.bench.slot);
        start_demo(s, Some(d));
    }
    animate_room(s);
}

/// The missing outfits, from Nucleus: each post is asked for until the catalogue has taken it, and the box fills as they
/// are installed.
unsafe fn fetch(s: &mut Room) {
    let (Some(f), Some(h)) = (&mut s.getting, nucleus_page::host()) else { return };
    f.age += 1;
    f.idle += 1;
    if let Some(feed) = (h.feed)() {
        f.feed = feed;
    }
    if crate::stage_looks::scans() != f.scans {
        f.scans = crate::stage_looks::scans();
        f.idle = 0;
        s.have = outfits(&s.mods);
        load_fighter(s, s.ck);
    }
    let lacks = missing(s);
    let Some(f) = &mut s.getting else { return };
    let settled = |post: &i64| f.feed.states.get(post).is_some_and(|st| !matches!(st.state, State::Waiting | State::Running(_)));
    let end = match f.feed.net {
        _ if lacks.is_empty() => Some("Outfits ready"),
        Net::Unreachable => Some("Nucleus can't be reached"),
        Net::Online => Some("Not while online"),
        // a post that is done with, and its outfit still not here
        _ if f.idle > 600 && lacks.iter().all(settled) => Some("Some outfits failed"),
        _ => None,
    };
    if f.age % 60 == 1 { // semantics: allow(menu drawing)
        if f.feed.net == Net::Ready {
            lacks.iter().filter(|&p| !f.feed.states.contains_key(p)).for_each(|&p| (h.act)(nucleus_page::Act::Get(p)));
        }
        toast(s, format!("Getting outfits: {} left", lacks.len()));
    }
    if let Some(end) = end {
        (h.close)();
        s.getting = None;
        toast(s, end.into());
    }
}

/// The portrait of a skin that is being saved: the fighter is drawn on a stand of its own, and the skin is made once the
/// picture is back, or without one if it does not come.
unsafe fn shoot(s: &mut Room) {
    let Some(shoot) = &mut s.saving else { return };
    shoot.stand.step();
    if let Some(at) = shoot.stand.drawn().filter(|_| !shoot.asked) {
        crate::stage_looks::shoot(at);
        shoot.asked = true;
    }
    shoot.frames -= 1;
    let picture = crate::stage_looks::shot();
    if picture.is_none() && shoot.frames > 0 {
        return;
    }
    if let Some(mut shoot) = s.saving.take() {
        shoot.stand.free();
    }
    let result = make_skin(s, picture);
    modal::note(s, result);
}

/// The hand moves over the 3 x 3 things of a page (`dy`: down is +1). Right at the end of a row and up or down past the
/// edge go to the next page. None: it left to the left.
fn step_cursor(total: usize, at: usize, dx: i32, dy: i32) -> Option<usize> {
    let pages = total.div_ceil(9).max(1) as i32;
    let (mut page, mut row, mut col) = (at as i32 / 9, at as i32 % 9 / 3, at as i32 % 3 + dx);
    if col < 0 {
        return None;
    }
    let len = |page: i32| (total as i32 - page * 9).clamp(1, 9);
    if col > 2 || row * 3 + col >= len(page) {
        if pages == 1 || dx == 0 {
            return Some(at);
        }
        (page, col) = ((page + 1) % pages, 0);
    }
    row += dy;
    if row < 0 || row * 3 >= len(page) {
        page = (page + dy).rem_euclid(pages);
        row = if dy > 0 { 0 } else { (len(page) - 1) / 3 };
    }
    Some((page * 9 + (row * 3 + col).min(len(page) - 1)) as usize)
}

/// The bench alone: up and down choose a knob, left and right turn it.
unsafe fn tune_controls(s: &mut Room, press: i32, dx: i32, dy: i32) {
    let m = s.bench.slot;
    if press & HSD_PAD_B != 0 {
        hsd::sfxBack();
        s.bench.editing = false;
        s.trying = false;
        start_demo(s, None);
        return sync_bench(s);
    }
    if dy != 0 {
        hsd::sfxMove();
        s.bench.field = (s.bench.field as i32 + 7 + dy) as usize % 7;
        refresh_crt(s);
    } else if dx != 0 {
        hsd::sfxMove();
        let shapes = bench::shape_names(s.ck, m).len() as i32;
        let n = [shapes, 12, 12, 9, 9, 9, 9][s.bench.field];
        s.bench.live[s.bench.field] = (s.bench.live[s.bench.field] as i32 + n + dx).rem_euclid(n) as u8;
        refresh_crt(s);
        let d = move_demo_for(s, m);
        start_demo(s, Some(d));
    } else if press & HSD_PAD_A != 0 {
        mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
        mark(s, None);
        let mut tokens = snapshot_current_worn(s);
        tokens[SLOT_MOVES + m] = format!("tune:{}", encode_tune(s.bench.live));
        s.worn = worn_from(s, &tokens);
        let at = s.worn[SLOT_MOVES + m].unwrap_or(0);
        s.cursors[SLOT_MOVES + m] = at;
        s.bench.editing = false;
        s.tray_key = NO_TRAY;
        let name = s.compartments[SLOT_MOVES + m][at].name.clone();
        go_to(s, SLOT_MOVES + m);
        autosave(s);
        toast(s, format!("Saved {name} to this shelf"));
    }
}

unsafe fn open_cards(s: &mut Room) {
    use melee_gx::own_fx::cards::PRESETS;
    let family = bench::card_family(s.ck, s.bench.slot);
    let slot = PRESETS.iter().position(|p| p.1 == family && p.2 == s.bench.live[0])
        .or_else(|| PRESETS.iter().position(|p| p.1 == family)).expect("card preset for every Workshop family");
    s.bench.live[0] = PRESETS[slot].2;
    s.editor = Some(editor::Editor::open(slot));
    refresh_crt(s);
    let demo = move_demo_for(s, s.bench.slot);
    start_demo(s, Some(demo));
}

const EDITOR_BUTTONS: i32 = HSD_PAD_A | HSD_PAD_B | HSD_PAD_X | HSD_PAD_Y | HSD_PAD_Z | HSD_PAD_L | HSD_PAD_R | HSD_PAD_START;

unsafe fn controls(s: &mut Room, pad: HSD_PadStatus) {
    let press = pad.trigger as i32;
    let (dx, dy) = modal::stick_step(&mut s.held, pad.stickX, pad.stickY);

    if let Some(editor) = &mut s.editor {
        if dx != 0 || dy != 0 || press & EDITOR_BUTTONS != 0 {
            if editor.controls(press, dx, -dy) {
                s.editor = None;
                hsd::sfxBack();
            } else {
                hsd::sfxMove();
            }
            refresh_crt(s);
        }
        return;
    }
    if pad.subStickX.unsigned_abs() > 18 {
        s.angle += pad.nml_subStickX * 0.065;
    }
    if pad.subStickY.unsigned_abs() > 22 {
        s.zoom = (s.zoom + 0.028 * pad.nml_subStickY.clamp(-1., 1.)).clamp(-0.65, 1.);
    }
    s.hold = adjust::hold(&pad);
    if s.bench.editing {
        return tune_controls(s, press, dx, -dy);
    }
    if press & HSD_PAD_Z != 0 {
        return undo_step(s);
    }
    if let Some(open) = s.open {
        modal::controls(s, open, press, dx, dy);
        // the menu may have taken off the prop that is adjusted
        if s.adjust.as_ref().is_some_and(|a| adjust::find(placed(s), a.id).is_none()) {
            adjust::close(s);
        }
        return;
    }
    if press & HSD_PAD_START != 0 {
        return modal::open(s, modal::Menu::Room);
    }
    if s.adjust.is_some() {
        return adjust::controls(s, &pad);
    }
    if press & HSD_PAD_Y != 0 {
        return modal::open(s, modal::Menu::Fighter);
    }
    let by = |right, left| (press & right != 0) as usize + 2 * (press & left != 0) as usize;
    let (turn, shelf) = (by(HSD_PAD_R, HSD_PAD_L), by(HSD_PAD_DPADRIGHT, HSD_PAD_DPADLEFT));
    if turn == 1 || turn == 2 {
        hsd::sfxMove();
        let stocked = |f: &usize| s.compartments[FURNITURE[*f].1.clone()].iter().any(|c| !c.is_empty());
        let next = (1..3).map(|k| (furniture(s.slot) + k * turn) % 3).find(stocked);
        return go_to(s, next.map_or(s.slot, |f| s.last[f]));
    }
    if shelf != 0 {
        hsd::sfxMove();
        let shelves = FURNITURE[furniture(s.slot)].1.clone();
        let (first, n) = (shelves.start, shelves.len());
        let next = |i: usize| first + (i + if shelf == 2 { n - 1 } else { 1 }) % n;
        let mut slot = next(s.slot - first);
        while s.compartments[slot].is_empty() && slot != s.slot {
            slot = next(slot - first);
        }
        return go_to(s, slot);
    }
    if let Some(at) = s.wearing {
        return wearing_controls(s, at, press, dx, dy);
    }
    if dx != 0 || dy != 0 {
        match step_cursor(s.compartments[s.slot].len(), s.cursors[s.slot], dx, -dy) {
            None if wearing(s).is_empty() => {}
            None => {
                hsd::sfxMove();
                s.wearing = Some(0);
            }
            Some(next) if next != s.cursors[s.slot] => {
                hsd::sfxMove();
                s.cursors[s.slot] = next;
                moved(s);
            }
            _ => {}
        }
    }
    if press & HSD_PAD_A != 0 {
        equip(s);
    } else if press & HSD_PAD_X != 0 {
        modal::open(s, modal::Menu::Item);
    } else if press & HSD_PAD_B != 0 {
        modal::open(s, modal::Menu::Room);
    }
}

/// The hand is in the Wearing list.
unsafe fn wearing_controls(s: &mut Room, at: usize, press: i32, dx: i32, dy: i32) {
    let list = wearing(s);
    let Some(row) = list.get(at.min(list.len().saturating_sub(1))) else {
        s.wearing = None;
        return;
    };
    s.wearing = Some(at.min(list.len() - 1));
    if dx > 0 || press & HSD_PAD_B != 0 {
        hsd::sfxMove();
        s.wearing = None;
    } else if dy != 0 {
        hsd::sfxMove();
        s.wearing = Some((at as i32 - dy).rem_euclid(list.len() as i32) as usize);
    } else if press & (HSD_PAD_A | HSD_PAD_X) != 0 {
        let options = press & HSD_PAD_X != 0;
        match row.what {
            What::Prop(id) if options => modal::open(s, modal::Menu::Prop(id)),
            What::Prop(id) => {
                hsd::sfxForward();
                adjust::enter(s, id, false);
            }
            What::Shelf(slot) => {
                s.cursors[slot] = s.worn[slot].unwrap_or(0);
                go_to(s, slot);
                if options {
                    modal::open(s, modal::Menu::Item);
                } else {
                    hsd::sfxForward();
                }
            }
        }
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn ease(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    ease(((x - e0) / (e1 - e0)).clamp(0., 1.))
}

/// How far the furniture is out of the picture to the right, and the steps in front of it.
fn slides(s: &Room) -> (f32, f32) {
    let all = 16. * s.arrive * s.arrive + 30. * ease(s.close);
    (all, all + 30. * ease(s.bench_focus))
}

/// Where a thing stands on the steps: its place, size and turn.
fn on_steps(s: &Room, idx: usize) -> ([f32; 3], f32, f32) {
    let item = &s.compartments[s.slot][idx];
    let spot = SPOTS[idx % 9];
    let [cx, cz, ymin, _] = item.box4;
    let chosen = at_hand(s, idx);
    let angle = if chosen { item.angle + 0.28 * (0.5 * s.pulse).sin() } else { item.angle };
    let (sa, ca) = angle.sin_cos();
    let size = item.scale;
    let is_blaster = s.slot == SLOT_MOVES && blaster_idx(s.ck).is_some();
    let is_flame = s.slot == SLOT_MOVES + 2;
    let perch = if s.slot == 0 || is_blaster {
        0.22
    } else if s.slot >= SLOT_MOVES && !is_flame {
        0.32
    } else if is_flame {
        0.12
    } else {
        0.04
    };
    let lift = s.tray_pop * s.tray_pop * 0.38 + if chosen { 0.32 + 0.1 * s.pulse.sin() } else { 0. };
    let back = if s.slot >= SLOT_MOVES && !is_blaster { 0.12 } else { 0.35 };
    let x = spot[0] + slides(s).1 - size * (cx * ca + cz * sa);
    ([x, spot[1] + perch - size * ymin + lift, spot[2] - back - size * (-cx * sa + cz * ca)], size, angle)
}

/// The hand is at this thing of the shelf.
fn at_hand(s: &Room, idx: usize) -> bool {
    s.wearing.is_none() && s.cursors[s.slot] == idx
}

unsafe fn animate_room(s: &mut Room) {
    // the fighter holds still while a prop is adjusted
    if s.adjust.is_none() || s.frame == 0. {
        s.frame += 1.;
        if let Some(demo) = s.demo {
            s.demo_tick += 1;
            match demo {
                Demo::Landing => {
                    if s.frame >= (*s.acts.landing.tree).frames {
                        start_demo(s, None);
                    }
                }
                Demo::Laser(..) => {
                    if let Some(clips) = &s.acts.spacie_laser {
                        match s.demo_tick {
                            7 => set_clip(s, clips[1].tree),
                            31 => set_clip(s, clips[2].tree),
                            49.. => start_demo(s, None),
                            _ => {}
                        }
                    } else if s.demo_tick >= 46 {
                        start_demo(s, None);
                    }
                }
                Demo::Shine(..) => {
                    if let Some(clips) = &s.acts.spacie_shine {
                        match s.demo_tick {
                            4 => set_clip(s, clips[1].tree),
                            32 => set_clip(s, clips[2].tree),
                            44.. => start_demo(s, None),
                            _ => {}
                        }
                    } else if s.demo_tick >= 44 {
                        start_demo(s, None);
                    }
                }
                Demo::Fire(..) => {
                    if s.demo_tick >= 43 {
                        start_demo(s, None);
                    }
                }
                Demo::Aura(m, ..) => {
                    let end = ((*s.acts.specials[m].tree).frames as u16).clamp(32, 54);
                    if s.demo_tick >= end {
                        start_demo(s, None);
                    }
                }
            }
        } else if s.frame >= (*s.plain.bodies[0].idle).frames {
            HSD_JObjReqAnimAll(s.fighter, 0.);
            s.frame = 0.;
        }
        HSD_JObjAnimAll(s.fighter);
    }
    if !(*s.fighter).child.is_null() {
        let tr = &mut (*(*s.fighter).child).translate;
        tr.x = tr.x.clamp(-2.5, 2.5);
        tr.y = tr.y.clamp(-1.2, 4.2);
        tr.z = tr.z.clamp(-2.5, 2.5);
    }

    pose(s.fighter, HOME, s.fighter_y, 2., s.fighter_scale, s.angle);

    if let (Some(Demo::Laser(..)), Some(bi)) = (s.demo, blaster_idx(s.ck)) {
        if (3..43).contains(&s.demo_tick) {
            mark_dirty(s.fighter);
            let rhave_idx = if s.ck == 2 { 67 } else { 61 };
            let rhave = nth_joint(s.fighter, rhave_idx);
            if !rhave.is_null() {
                jobj::HSD_JObjSetupMatrix(rhave);
                let hold = (*s.held_blasters[bi]).child;
                (*hold).flags = ((*hold).flags | JOBJ_USER_DEF_MTX as u32) & !(JOBJ_MTX_DIRTY as u32);
                (*hold).mtx = (*rhave).mtx;
                let muzzle = (*hold).child;
                mark_dirty(muzzle);
                jobj::HSD_JObjSetupMatrix(muzzle);
                let m = (*muzzle).mtx;
                s.muzzle_pos = [m[0][3], m[1][3], m[2][3]];
                let dir = norm([m[0][2], m[1][2], m[2][2]]);
                if s.demo_tick <= 11 {
                    s.shot_origin = s.muzzle_pos;
                    s.shot_dir = dir;
                }
            }
        }
    }

    let toward = |v: f32, on: bool| (v + if on { 1. / 16. } else { -1. / 16. }).clamp(0., 1.);
    s.bench_focus = toward(s.bench_focus, s.bench.editing);
    s.close = toward(s.close, s.adjust.is_some());
    s.arrive = (s.arrive - 1. / 12.).max(0.);
    s.tray_pop = (s.tray_pop - 1. / 9.).max(0.);
    s.pulse = (s.pulse + 0.13) % (2. * std::f32::consts::TAU);

    // one camera for every piece of furniture, that comes nearer to the fighter for Adjust
    let (near, zoom) = (ease(s.close), s.zoom);
    let x = mix(HOME + 6.9 * (1. - zoom), HOME + 2.2 * (1. - zoom.max(0.)), near);
    let y = mix(6.6 + 3.6 * zoom, 7.4 + 1.1 * zoom, near);
    let z = mix(40.5 - 20. * zoom, 34. - 15.5 * zoom, near);
    s.eye = [x + mix(3.2, 0.6, near), y + mix(7.6 - 5.6 * zoom, 3.0, near), z];
    cobj_world::HSD_CObjSetInterest(s.cam, &mut Vec3 { x, y, z: 1. });
    cobj_world::HSD_CObjSetEyePosition(s.cam, &mut Vec3 { x: s.eye[0], y: s.eye[1], z: s.eye[2] });

    let (out, steps) = slides(s);
    for (tree, [x, y, z]) in s.bases.into_iter().zip(SPOTS) {
        pose(tree, x + steps, y, z, 0.45, 0.);
    }
    if let Some(star) = s.finial {
        let [x, y, z] = cupboard::pediment_top(out);
        pose(star, x, y - 0.10, z, 0.20, cupboard::CUPBOARD_YAW);
    }
    let is_blaster = s.slot == SLOT_MOVES && blaster_idx(s.ck).is_some();
    for &(idx, tree) in &s.tray_models {
        let ([x, y, z], size, angle) = on_steps(s, idx);
        pose(tree, x, y, z, size, angle);
        if is_blaster {
            hsd::HSD_JObjSetRotationX(tree, -0.24);
            mark_dirty(tree);
            jobj::HSD_JObjSetupMatrix((*(*tree).child).child);
        }
    }
    let at = s.cursors[s.slot] % 9;
    let sway = 0.13 * s.pulse.sin();
    let [x, y, z] = if s.slot >= SLOT_PROPS {
        add(cupboard::cubby_spot(at, out), [-1.55 + sway, 0.45, 2.4])
    } else {
        add(SPOTS[at], [steps - 2.05 + sway, 2.75, 2.2])
    };
    pose(s.glove, x, y, z, 0.28, 0.);
    hsd::HSD_JObjSetRotationZ(s.glove, -0.45);
}

/// What is on the fighter in the picture: the props, and the one or the set that the hand is at.
fn shown_props(s: &Room) -> Vec<PropInstance> {
    let mut list = placed(s).to_vec();
    if s.trying && s.wearing.is_none() && s.adjust.is_none() {
        match s.compartments[s.slot].get(s.cursors[s.slot]).map(|it| &it.kind) {
            Some(Kind::Prop { id }) => drop(adjust::put(&mut list, id)),
            Some(Kind::Assembly { index }) => drop(s.assemblies.get(*index).map(|set| props::assembly::spawn_assembly(&mut list, set))),
            _ => {}
        }
    }
    list
}

unsafe extern "C" fn draw(g: *mut HSD_GObj, _: isize) {
    let s = &*(*g).user_data.cast::<Room>();
    if cobj::HSD_CObjSetCurrent(s.cam) {
        lobj::HSD_LObj_803668EC(s.lights);
        lobj::HSD_LObjSetupInit(s.cam);
        let worn = s.worn[s.slot];
        let steps = s.close < 1. && s.bench_focus < 1.;
        let held_gun = if matches!(s.demo, Some(Demo::Laser(..))) && (3..43).contains(&s.demo_tick) {
            blaster_idx(s.ck).map(|bi| (*s.held_blasters[bi]).child)
        } else {
            None
        };
        for i in 0..3 {
            let show = |tree| jobj::HSD_JObjDispAll(tree, null(), gobj::HSD_GObj_80390EB8(i), 0);
            for tree in [s.room, s.base, s.fighter] {
                show(tree);
            }
            for &tree in &s.ambient {
                show(tree);
            }
            if let Some(star) = s.finial.filter(|_| s.slot >= SLOT_PROPS && s.close < 1.) {
                show(star);
            }
            if let Some(gun) = held_gun {
                show(gun);
            }
            if !steps {
                continue;
            }
            if s.slot < SLOT_PROPS {
                for idx in s.tray_span.clone() {
                    show(s.bases[idx % 9]);
                }
            }
            for &(idx, tree) in &s.tray_models {
                if Some(idx) != worn {
                    show(tree);
                }
            }
        }
        let view = (*s.cam).view_mtx;
        props::render::draw_on_jobj_tree(s.fk, s.fighter, &view, &shown_props(s));
        toy_box(s);
        if s.slot >= SLOT_PROPS && s.close < 1. {
            let start = s.cursors[s.slot] / 9 * 9;
            for (idx, item) in s.compartments[s.slot].iter().enumerate().skip(start).take(9) {
                let chosen = at_hand(s, idx);
                let [x, y, z] = cupboard::cubby_spot(idx % 9, slides(s).0);
                let at = [x, y + if chosen { 0.22 + 0.08 * s.pulse.sin() } else { 0. }, z];
                let yaw = if chosen { s.pulse * 0.55 } else { cupboard::CUPBOARD_YAW + 0.35 + idx as f32 * 0.5 };
                match &item.kind {
                    Kind::Prop { id } => match props::registry::by_id(id) {
                        Some(def) => props::render::draw_pedestal_prop(def, &view, at, 1.10, yaw, [255; 4]),
                        None => props::render::draw_pedestal_custom(id, &view, at, 1.10, yaw, [255; 4]),
                    },
                    Kind::Assembly { index } => {
                        if let Some(set) = s.assemblies.get(*index) {
                            props::render::draw_assembly_miniature(set, &view, at, 1.12, yaw);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(contact) = s.adjust.as_ref().and_then(|a| a.contact).filter(|_| s.open.is_none()) {
            props::render::draw_contact(&view, &contact, s.pulse);
        }
        if steps && s.wearing.is_none() && !s.tray_span.is_empty() {
            for i in 0..3 {
                jobj::HSD_JObjDispAll(s.glove, null(), gobj::HSD_GObj_80390EB8(i), 0);
            }
        }
        cobj::HSD_CObjEndCurrent();
    }
    hud::draw(s);
}

fn star(c: &mut Canvas, x: f32, y: f32, r: f32, gold: u32) {
    for j in -(r as i32)..=(r as i32) {
        let k = (1. - (j as f32 / r).abs()).powi(3);
        let w = r * k + 0.6;
        c.rect(x - w, y + j as f32, 2. * w, 1., gold);
    }
    c.disc(x, y, r * 0.18, 0xfffcd5ff, 0, 0.);
}

fn paint_move_tabs(ck: usize) -> Box<[u8]> {
    let mut c = Canvas::new(512., 512., 1.);
    let mut font = Font::new();
    for (i, title) in cast_tabs(ck).into_iter().enumerate() {
        let y = 6. + 60. * i as f32;
        c.round_box(8., y, 236., 54., 11., 0xe4f9ffff, 0x163d6eff, 4.);
        c.round_box(14., y + 6., 224., 42., 7., 0x6de2ffff, 0xffffffd0, 2.);
        let mut st = TextStyle { bold: 2.0, shear: 0.10, ..TextStyle::plain(31., 0x0e2242ff) };
        st.size *= (198. / measure(&mut font, title, &st)).min(1.);
        let tw = measure(&mut font, title, &st);
        c.text(&mut font, title, 126. - tw / 2., y + 27. - st.size * 0.52, &st);

        c.round_box(264., y, 236., 48., 10., 0x142648ff, 0x55b8e8ff, 3.5);
        c.round_box(270., y + 6., 224., 36., 6., 0x101c38ff, 0, 0.);
        let mut sti = TextStyle { bold: 1.5, shear: 0.09, ..TextStyle::plain(28., 0xbceaffff) };
        sti.size *= (198. / measure(&mut font, title, &sti)).min(1.);
        let twi = measure(&mut font, title, &sti);
        c.text(&mut font, title, 382. - twi / 2., y + 24. - sti.size * 0.52, &sti);
    }
    hud::texture(c)
}

fn bake_sprite(c: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], f: impl Fn(f32, f32) -> f32) {
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for py in 0..h {
        let ny = ((py as f32 + 0.5) / h as f32) * 2. - 1.;
        for px in 0..w {
            let nx = ((px as f32 + 0.5) / w as f32) * 2. - 1.;
            let a = (f(nx, ny).clamp(0., 1.) * 255. + 0.5) as u8;
            rgba.extend_from_slice(&[255, 255, 255, a]);
        }
    }
    c.pic(&Pic { w, h, rgba }, x0, y0, w as f32, h as f32, 0.5, false, 0.);
}

fn finish() -> Box<[u8]> {
    let mut c = Canvas::new(1024., 1024., 1.);
    let mut font = Font::new();
    let gold = 0xffc44cff;
    let dark = 0x481c17ff;
    c.vgrad(0., 0., 640., 320., 0x771523ff, 0xef3225ff);
    c.round_box(7., 7., 626., 306., 22., 0x8e2e1aff, gold, 6.);
    c.round_box(22., 22., 596., 276., 16., 0x1b2046ff, dark, 6.);
    c.vgrad(36., 38., 568., 246., 0x131734ff, 0x344392ff);
    for row in 0..7 {
        for col in 0..14 {
            let x = 49. + 40. * col as f32 + 20. * (row % 2) as f32;
            let y = 53. + 36. * row as f32;
            c.disc(x, y, 3., 0x899eff50, 0, 0.);
        }
    }
    for (x, y, r) in [(82., 116., 36.), (116., 81., 14.), (533., 147., 19.), (558., 88., 32.), (287., 182., 13.)] {
        star(&mut c, x, y, r, gold);
    }
    let label = TextStyle { top: 0xffffe0ff, bottom: gold, bold: 2., rot: 5., shear: 0.18, track_em: -0.03, ..TextStyle::plain(78., 0) };
    let x = 320. - measure(&mut font, "TOY BOX", &label) / 2.;
    for (dy, ow, outline) in [(8., 12., 0x0a0a18ff), (0., 10., 0xfff1cbff), (0., 7., 0x1f0d1cff)] {
        c.text(&mut font, "TOY BOX", x, 66. + dy, &TextStyle { ow, outline, ..label });
    }
    c.vgrad(0., 330., 640., 128., 0x721124ff, 0xe2312cff);
    c.vgrad(0., 468., 640., 150., 0x111328ff, 0x343c67ff);
    c.vgrad(0., 628., 640., 96., 0x4e101dff, 0xb62529ff);
    c.vgrad(0., 734., 640., 44., 0x943619ff, 0xffdb68ff);
    for y in [330., 440., 628., 706.] {
        c.vgrad(0., y, 640., 18., 0x8a3c1aff, gold);
        c.rect(0., y + 6., 640., 3., 0xfff9bdff);
    }
    for x in [14., 574.] {
        c.round_box(x, 330., 52., 128., 6., gold, dark, 3.);
        c.vgrad(x + 5., 335., 42., 118., 0xf9dd83ff, 0xb05d1eff);
        for y in [353., 435.] {
            c.disc(x + 26., y, 10., 0xf1a544ff, 0x72241aff, 3.);
            c.disc(x + 24., y - 2., 4., 0xfff4c8ff, 0, 0.);
        }
    }
    for x in [0., 624.] {
        c.rect(x, 468., 16., 150., gold);
    }
    for i in 0..16 {
        c.disc(120., 899., 110. - i as f32 * 5., 0x19091919, 0, 0.);
    }
    star(&mut c, 368., 900., 108., gold);
    for w in [21., 16., 10., 5.] {
        c.disc(570., 899., 60. + w / 2., 0, 0xffbf3048, w);
    }
    c.disc(570., 899., 62., 0, 0xfffdbdff, 5.);

    // Five outfit tabs + workbench steel casing swatch in row 5..7.
    for (i, title) in SHELVES[..SLOT_MOVES].iter().enumerate() {
        let y = 6. + 56. * i as f32;
        c.round_box(660., y, 172., 54., 11., 0xfff0beff, 0x6e2816ff, 4.);
        c.round_box(666., y + 6., 160., 42., 7., 0xffd35eff, 0xffffffd0, 2.);
        let mut st = TextStyle { bold: 2.0, shear: 0.11, ..TextStyle::plain(32., 0x3b1312ff) };
        st.size *= (144. / measure(&mut font, title, &st)).min(1.);
        let tw = measure(&mut font, title, &st);
        c.text(&mut font, title, 746. - tw / 2., y + 27. - st.size * 0.52, &st);

        c.round_box(842., y, 172., 46., 10., 0x3a1322ff, 0xc98b3aff, 3.5);
        c.round_box(848., y + 6., 160., 34., 6., 0x221738ff, 0, 0.);
        let mut sti = TextStyle { bold: 1.5, shear: 0.09, ..TextStyle::plain(27., 0xf2d7a4ff) };
        sti.size *= (142. / measure(&mut font, title, &sti)).min(1.);
        let twi = measure(&mut font, title, &sti);
        c.text(&mut font, title, 928. - twi / 2., y + 23. - sti.size * 0.52, &sti);
    }
    // Brushed slate-indigo metal chassis texture for the 3D FX Workbench cabinet (y = 300..446).
    c.vgrad(660., 300., 354., 146., 0x161b28ff, 0x2b354eff);
    c.round_box(666., 306., 342., 134., 10., 0x1c2336ff, 0xd49a42ff, 4.);
    for vy in (324..424).step_by(14) {
        c.rect(684., vy as f32, 306., 4., 0x0d111cff);
    }

    c.disc(900., 494., 22., 0xffc83cff, 0x5c2012ff, 4.5);
    c.disc(894., 488., 7., 0xffffe4ff, 0, 0.);
    c.disc(964., 494., 22., 0x5ee4ffff, 0x133868ff, 4.5);
    c.disc(958., 488., 7., 0xf0ffffff, 0, 0.);

    let hex_sd = |x: f32, y: f32, r_in: f32| x.abs().max(0.5 * x.abs() + 0.8660254 * y.abs()) - r_in;
    bake_sprite(&mut c, UV_HEX_CORE, |x, y| {
        let d = hex_sd(x, y, 0.74);
        let aura = smooth(0.15, -0.02, d) * 0.42;
        let inside = smooth(0.02, -0.03, d);
        let base = 0.34 + 0.48 * (1. + d / 0.74).clamp(0., 1.).powf(1.3);
        let (gx, gy) = (((x * 8.5 + 8.).fract() - 0.5).abs(), ((y * 8.5 + 8.).fract() - 0.5).abs());
        let dr = 0.17 + 0.18 * ((x * 3.4 - y * 2.7).sin() * 0.5 + 0.5);
        let dots = smooth(dr + 0.08, dr - 0.05, (gx * gx + gy * gy).sqrt()) * 0.42;
        let sheen = smooth(0.24, 0., (x * 0.72 + y * 0.68 + 0.1).abs()) * 0.34;
        aura.max(inside * (base + dots + sheen))
    });
    bake_sprite(&mut c, UV_HEX_RIM, |x, y| {
        let d = hex_sd(x, y, 0.74);
        let d2 = hex_sd(x, y, 0.50);
        let outer = smooth(0.06, 0.015, d.abs()) + smooth(0.18, 0., d.abs()) * 0.36;
        let inner = smooth(0.042, 0.010, d2.abs()) * 0.86;
        let r_out = 0.74 / 0.8660254;
        let mut corners = 0.0f32;
        for (vx, vy) in [(0., r_out), (0., -r_out), (0.74, 0.5 * r_out), (-0.74, 0.5 * r_out), (0.74, -0.5 * r_out), (-0.74, -0.5 * r_out)] {
            let cd = ((x - vx).powi(2) + (y - vy).powi(2)).sqrt();
            corners = corners.max(smooth(0.16, 0., cd) * 0.9);
        }
        (outer + inner).max(corners)
    });
    bake_sprite(&mut c, UV_BEAM, |x, y| {
        let cap = smooth(1.0, 0.72, x.abs());
        let ay = y.abs();
        (smooth(0.24, 0., ay) * 0.96 + smooth(0.92, 0., ay).powi(2) * 0.56) * cap
    });
    bake_sprite(&mut c, UV_BOLT, |x, y| {
        let cap = smooth(0.98, 0.76, x.abs());
        let w1 = 0.42 * (x * 13.5).sin() + 0.18 * (x * 29.0 + 1.1).sin();
        let w2 = -0.35 * (x * 17.5 + 0.8).sin() + 0.16 * (x * 35.0).cos();
        let a1 = smooth(0.17, 0.02, (y - w1).abs()) + smooth(0.44, 0., (y - w1).abs()) * 0.30;
        let a2 = smooth(0.14, 0.02, (y - w2).abs()) * 0.78;
        a1.max(a2) * cap
    });
    bake_sprite(&mut c, UV_FLAME, |x, y| {
        let v = ((0.94 - y) / 1.88).clamp(0., 1.);
        let half_w = (1. - v).powf(0.56) * (0.20 + 0.72 * (v * 3.1).min(1.));
        let sway = 0.10 * (v * 7.2).sin() * v;
        let crown = 0.14 * v * v * (x * 7.2).cos();
        let d = (x - sway).abs() - (half_w + crown);
        let body = smooth(0.12, -0.08, d) * smooth(0., 0.12, v) * smooth(1.0, 0.82, v);
        let spine = smooth(0.32, 0., (x - sway * 0.6).abs()) * (1. - v * 0.55) * 0.45;
        body * (0.72 + spine)
    });
    bake_sprite(&mut c, UV_BURST, |x, y| {
        let r = (x * x + y * y).sqrt();
        let ang = y.atan2(x);
        let rays = (ang * 4.).cos().abs().powf(5.) * 0.88 + ((ang + 0.3927) * 4.).cos().abs().powf(7.) * 0.58;
        let reach = 0.18 + 0.78 * rays;
        (smooth(reach, reach * 0.14, r) + smooth(0.30, 0., r) * 0.85).clamp(0., 1.) * smooth(0.98, 0.78, r)
    });

    hud::texture(c)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale3(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if l > 1e-5 { [a[0] / l, a[1] / l, a[2] / l] } else { [0., 0., 1.] }
}

fn rot_y([x, y, z]: [f32; 3], pivot: [f32; 3], ang: f32) -> [f32; 3] {
    let (s, c) = ang.sin_cos();
    let (dx, dz) = (x - pivot[0], z - pivot[2]);
    [pivot[0] + dx * c + dz * s, y, pivot[2] - dx * s + dz * c]
}

fn billboard(eye: [f32; 3], center: [f32; 3], rx: f32, ry: f32, roll: f32, yaw_tilt: f32) -> [[f32; 3]; 4] {
    let v = norm(sub(eye, center));
    let (sy, cy) = yaw_tilt.sin_cos();
    let fwd = [v[0] * cy + v[2] * sy, v[1], -v[0] * sy + v[2] * cy];
    let r0 = norm(cross([0., 1., 0.], fwd));
    let u0 = cross(fwd, r0);
    let (sr, cr) = roll.sin_cos();
    let right = add(scale3(r0, cr * rx), scale3(u0, sr * rx));
    let up = add(scale3(u0, cr * ry), scale3(r0, -sr * ry));
    [
        add(sub(center, right), up),
        add(add(center, right), up),
        sub(add(center, right), up),
        sub(sub(center, right), up),
    ]
}

fn beam_quad(eye: [f32; 3], p0: [f32; 3], p1: [f32; 3], half_w: f32, roll: f32) -> [[f32; 3]; 4] {
    let axis = norm(sub(p1, p0));
    let mid = scale3(add(p0, p1), 0.5);
    let mut s0 = cross(axis, norm(sub(eye, mid)));
    if s0[0] * s0[0] + s0[1] * s0[1] + s0[2] * s0[2] < 1e-4 {
        s0 = cross(axis, [0., 1., 0.]);
    }
    let s0 = norm(s0);
    let s1 = cross(axis, s0);
    let (sr, cr) = roll.sin_cos();
    let side = scale3(add(scale3(s0, cr), scale3(s1, sr)), half_w);
    [add(p0, side), add(p1, side), sub(p1, side), sub(p0, side)]
}

/// Modulated, alpha-blended textured quads seen through `view`, for [`textured_quad`].
unsafe fn textured_quads(view: *mut [f32; 4]) {
    use melee_runtime::tu::hsd_3A76::ext as gx;
    gx::GXSetCurrentMtx(0);
    gx::GXLoadPosMtxImm(view, 0);
    gx::GXSetZMode(1, GX_LEQUAL as _, 1);
    gx::GXSetCullMode(GX_CULL_NONE as _);
    gx::GXSetNumChans(0);
    gx::GXClearVtxDesc();
    gx::GXSetVtxAttrFmt(0, GX_VA_POS as _, GX_POS_XYZ as _, GX_F32 as _, 0);
    gx::GXSetVtxDesc(GX_VA_POS as _, GX_DIRECT as _);
    gx::GXSetVtxAttrFmt(0, GX_VA_TEX0 as _, GX_TEX_ST as _, GX_F32 as _, 0);
    gx::GXSetVtxDesc(GX_VA_TEX0 as _, GX_DIRECT as _);
    gx::GXSetNumTexGens(1);
    gx::GXSetTexCoordGen2(0, GX_TG_MTX2x4 as _, GX_TG_TEX0 as _, GX_IDENTITY as _, 0, GX_PTIDENTITY as _);
    gx::GXSetNumTevStages(1);
    gx::GXSetTevOrder(0, 0, 0, GX_COLOR_NULL as _);
    gx::GXSetColorUpdate(1);
    gx::GXSetAlphaUpdate(0);
    melee_runtime::tu::lbrefract::ext::GXSetNumIndStages(0);
    melee_runtime::tu::sobjlib::ext::GXSetTevSwapMode(0, GX_TEV_SWAP0 as _, GX_TEV_SWAP0 as _);
    gx::GXSetTevColorIn(0, GX_CC_ZERO as _, GX_CC_TEXC as _, GX_CC_C0 as _, GX_CC_ZERO as _);
    gx::GXSetTevColorOp(0, GX_TEV_ADD as _, GX_TB_ZERO as _, GX_CS_SCALE_1 as _, 1, GX_TEVPREV as _);
    gx::GXSetTevAlphaIn(0, GX_CA_ZERO as _, GX_CA_TEXA as _, GX_CA_A0 as _, GX_CA_ZERO as _);
    gx::GXSetTevAlphaOp(0, GX_TEV_ADD as _, GX_TB_ZERO as _, GX_CS_SCALE_1 as _, 1, GX_TEVPREV as _);
    gx::GXSetTevColor(GX_TEVREG0 as _, GXColor { r: 255, g: 255, b: 255, a: 255 });
    gx::GXSetBlendMode(GX_BM_BLEND as _, GX_BL_SRCALPHA as _, GX_BL_INVSRCALPHA as _, GX_LO_NOOP as _);
    gx::GXSetAlphaCompare(GX_GREATER as _, 0, GX_AOP_AND as _, GX_ALWAYS as _, 0);
}

unsafe fn textured_quad(points: [[f32; 3]; 4], [l, a, r, b]: [f32; 4], tw: f32, th: f32) {
    use melee_runtime::tu::hsd_3A76::ext as gx;
    gx::GXBegin(GX_QUADS as _, 0, 4);
    for ([x, y, z], (u, v)) in points.into_iter().zip([(l, a), (r, a), (r, b), (l, b)]) {
        gx::GXPosition3f32(x, y, z);
        gx::GXTexCoord2f32(u / tw, v / th);
    }
    gx::GXEnd();
}

unsafe fn toy_box(s: &Room) {
    use melee_runtime::tu::hsd_3A76::ext as gx;
    textured_quads(cobj_world::HSD_CObjGetViewingMtxPtr(s.cam));

    let mut tex: GXTexObj = std::mem::zeroed();
    gx::GXInitTexObj(&mut tex, s.finish.as_ptr().cast_mut(), 1024, 1024, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
    gx::GXLoadTexObj(&mut tex, 0);

    let quad_wh = textured_quad;
    let quad = |points: [[f32; 3]; 4], uv: [f32; 4]| quad_wh(points, uv, 1024., 1024.);

    let (kind, here) = (furniture(s.slot), s.close < 1.);
    let (dx, steps_dx) = slides(s);
    let steps = kind < 2 && here && s.bench_focus < 1.;
    let (l, r) = (-2.3, 10.9);
    let brass = [2., 735., 638., 777.];
    let side = [2., 629., 638., 723.];
    let shadow = [2., 783., 238., 1017.];
    let chassis = [662., 302., 1012., 444.];
    let floor = |x, y, z, w: f32, d: f32, uv| quad([[x - w, y, z - d], [x + w, y, z - d], [x + w, y, z + d], [x - w, y, z + d]], uv);
    floor(HOME, -1.135, 2., 6.7, 6.5, shadow);
    if steps {
        floor(4.3 + steps_dx, -1.13, 0., 12., 11.4, shadow);
    }

    // The bench stands large behind the steps, where its screen and the moves' tabs show over them; to be tuned, alone
    // and nearer.
    let (alone, turn) = (ease(s.bench_focus), rot_y);
    let on_bench = move |[x, y, z]: [f32; 3]| -> [f32; 3] {
        let (x, z) = (x + 16.2, z - 1.0);
        let behind = [x * 1.42 + 4.3, y * 1.36, z - 9.6];
        let front = turn([x * 1.28 + 5.2, (y + 1.12) * 1.18 - 1.12, z], [5.2, 0., 0.], -0.08);
        let [x, y, z]: [f32; 3] = std::array::from_fn(|i| mix(behind[i], front[i], alone));
        [x + dx, y, z]
    };
    let wq = |pts: [[f32; 3]; 4], uv: [f32; 4]| quad(pts.map(on_bench), uv);
    let (wl, wr, wy0, wy1, wz_back, wz_top, wz_bot) = (-20.8, -11.6, -1.12, 9.5, -2.6, 1.6, 3.3);
    if kind == 1 && here {
        wq([[wl, wy1, wz_back], [wr, wy1, wz_back], [wr, wy1, wz_top], [wl, wy1, wz_top]], chassis);
        wq([[wl, wy1, wz_top], [wr, wy1, wz_top], [wr, wy1 - 0.34, wz_top + 0.06], [wl, wy1 - 0.34, wz_top + 0.06]], brass);
        wq([[wl, wy1, wz_back], [wl, wy1, wz_top], [wl, wy0, wz_bot], [wl, wy0, wz_back]], chassis);
        wq([[wr, wy1, wz_top], [wr, wy1, wz_back], [wr, wy0, wz_back], [wr, wy0, wz_bot]], chassis);
        wq([[wl, wy1, wz_back], [wr, wy1, wz_back], [wr, wy0, wz_back], [wl, wy0, wz_back]], chassis);
    }

    // The Toy Box's lid, with a tab for each shelf of outfits.
    if kind == 0 && here {
        let quad = |points: [[f32; 3]; 4], uv: [f32; 4]| quad(points.map(|[x, y, z]| [x + dx, y, z]), uv);
        quad([[l, 12.5, -9.], [r, 12.5, -9.], [r, 4., -6.6], [l, 4., -6.6]], [1., 1., 639., 319.]);
        quad([[l, 12.5, -9.5], [r, 12.5, -9.5], [r, 12.5, -9.], [l, 12.5, -9.]], brass);
        for x in [l, r] {
            quad([[x, 12.5, -9.5], [x, 12.5, -9.], [x, 4., -6.6], [x, 4., -7.1]], side);
        }
        let lid_z = |y: f32| -9.02 - (y - 12.5) * 0.28;
        let tab_quad = |x0: f32, x1: f32, y0: f32, y1: f32, z_bias: f32, uv: [f32; 4]| {
            let (z0, z1) = (lid_z(y0) + z_bias, lid_z(y1) + z_bias);
            quad([[x0, y1, z1], [x1, y1, z1], [x1, y0, z0], [x0, y0, z0]], uv);
        };
        for i in 0..5 {
            let x0 = -2.2 + i as f32 * 2.62;
            let x1 = x0 + 2.48;
            let empty = s.compartments[i].is_empty();
            if empty {
                gx::GXSetTevColor(GX_TEVREG0 as _, GXColor { r: 120, g: 115, b: 130, a: 170 });
            }
            let active = i == s.slot;
            let y1 = if active { 13.48 + 0.10 * s.tray_pop } else { 13.20 };
            let y_uv = 6. + 56. * i as f32;
            let uv = if active { [660., y_uv, 832., y_uv + 54.] } else { [842., y_uv, 1014., y_uv + 46.] };
            tab_quad(x0, x1, 12.44, y1, if active { 0.03 } else { 0. }, uv);
            if empty {
                gx::GXSetTevColor(GX_TEVREG0 as _, GXColor { r: 255, g: 255, b: 255, a: 255 });
            }
            if s.worn[i].is_some() {
                tab_quad(x1 - 0.34, x1 + 0.04, y1 - 0.32, y1 + 0.04, 0.07, [874., 468., 926., 520.]);
            }
        }
    }

    // The fighter's four specials along the top of the bench.
    if kind == 1 && here {
        let mut mtex: GXTexObj = std::mem::zeroed();
        gx::GXInitTexObj(&mut mtex, s.move_tabs.as_ptr().cast_mut(), 512, 512, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
        gx::GXLoadTexObj(&mut mtex, 0);
        for m in 0..4 {
            let slot = SLOT_MOVES + m;
            let active = slot == s.slot;
            let mx0 = wl + 0.25 + m as f32 * 2.20;
            let mx1 = mx0 + 2.08;
            let my0 = wy1 - 0.02;
            let my1 = wy1 + if active { 0.96 + 0.10 * s.tray_pop } else { 0.76 };
            let mz = wz_top - 0.05;
            let y_uv = 6. + 60. * m as f32;
            let uv = if active { [8., y_uv, 244., y_uv + 54.] } else { [264., y_uv, 500., y_uv + 48.] };
            quad_wh(
                [[mx0, my1, mz], [mx1, my1, mz], [mx1, my0, mz], [mx0, my0, mz]].map(on_bench),
                uv,
                512.,
                512.,
            );
        }
        gx::GXLoadTexObj(&mut tex, 0);
        for m in 0..4 {
            let slot = SLOT_MOVES + m;
            if s.worn[slot].is_some() {
                let active = slot == s.slot;
                let mx1 = wl + 0.25 + m as f32 * 2.20 + 2.08;
                let my1 = wy1 + if active { 0.96 + 0.10 * s.tray_pop } else { 0.76 };
                let mz = wz_top + 0.02;
                quad_wh(
                    [[mx1 - 0.30, my1 + 0.04, mz], [mx1 + 0.04, my1 + 0.04, mz], [mx1 + 0.04, my1 - 0.30, mz], [mx1 - 0.30, my1 - 0.30, mz]]
                        .map(on_bench),
                    [938., 468., 990., 520.],
                    1024.,
                    1024.,
                );
            }
        }
    }

    if kind == 2 && here {
        let cell = s.wearing.is_none().then(|| s.cursors[s.slot] % 9);
        cupboard::draw(&s.cupboard_tex, s.slot - SLOT_PROPS, cell, s.pulse, s.tray_pop, dx);
        gx::GXLoadTexObj(&mut tex, 0);
    }

    if steps {
        let quad = |points: [[f32; 3]; 4], uv: [f32; 4]| quad(points.map(|[x, y, z]| [x + steps_dx, y, z]), uv);
        for row in 0..3 {
            let y = SPOTS[3 * row][1] - 0.44;
            let z = -6.6 + 4.4 * row as f32;
            let d = z + 4.4;
            quad([[l, y, z], [r, y, z], [r, y, d], [l, y, d]], [1., 469., 639., 617.]);
            quad([[l, y, d], [r, y, d], [r, -1.15, d], [l, -1.15, d]], [1., 331., 639., 457.]);
            for x in [l, r] {
                quad([[x, y, z], [x, y, d], [x, -1.15, d], [x, -1.15, z]], side);
            }
        }
        for x in [l + 0.4, r - 1.5] {
            quad([[x, 4.56, -6.55], [x + 1.1, 4.56, -6.55], [x + 1.1, 4.06, -6.18], [x, 4.06, -6.18]], brass);
        }
        for idx in s.tray_span.clone() {
            let [x, y, z] = SPOTS[idx % 9];
            floor(x + steps_dx, y - 0.43, z, 2.1, 2.1, shadow);
            if at_hand(s, idx) {
                let rr = 2.28 + 0.08 * s.pulse.sin();
                floor(x + steps_dx, y + 0.05, z, rr, rr, [490., 819., 650., 979.]);
            }
        }
    }
    if matches!(s.demo, Some(Demo::Landing)) && s.frame < 20. {
        let t = s.frame / 20.;
        for i in 0..12 {
            let a = i as f32 * 2.4;
            let d = (2.4 + 3.4 * t) * (1. - 0.12 * (i % 3) as f32);
            let (x, y, z) = (HOME + 2. * s.angle.sin() + d * a.cos(), s.burst_y + d * a.sin() + t, 5.);
            let w = (0.65 + 0.3 * (i % 3) as f32) * (1. - t);
            quad([[x - w, y + w, z], [x + w, y + w, z], [x + w, y - w, z], [x - w, y - w, z]], [256., 788., 480., 1012.]);
        }
    }

    // The bench's screen and knobs.
    if kind == 1 && here {
        let mut ctex: GXTexObj = std::mem::zeroed();
        gx::GXInitTexObj(&mut ctex, s.crt_tex.as_ptr().cast_mut(), 512, 512, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
        gx::GXLoadTexObj(&mut ctex, 0);
        let face = [
            [wl + 0.16, wy1 - 0.32, wz_top + 0.08],
            [wr - 0.16, wy1 - 0.32, wz_top + 0.08],
            [wr - 0.16, wy0 + 0.18, wz_bot + 0.04],
            [wl + 0.16, wy0 + 0.18, wz_bot + 0.04],
        ]
        .map(on_bench);
        quad_wh(face, [2., 2., 510., 510.], 512., 512.);
    }

    // Translucent 3D Move Miniatures on the Toy Box pedestals.
    gx::GXLoadTexObj(&mut tex, 0);
    gx::GXSetZMode(1, GX_LEQUAL as _, 0);
    gx::GXSetAlphaCompare(GX_ALWAYS as _, 0, GX_AOP_AND as _, GX_ALWAYS as _, 0);
    let set_fx = |rgb: [u8; 3], alpha: f32, additive: bool| {
        let dst = if additive { GX_BL_ONE } else { GX_BL_INVSRCALPHA };
        gx::GXSetBlendMode(GX_BM_BLEND as _, GX_BL_SRCALPHA as _, dst as _, GX_LO_NOOP as _);
        gx::GXSetTevColor(GX_TEVREG0 as _, GXColor { r: rgb[0], g: rgb[1], b: rgb[2], a: (alpha.clamp(0., 1.) * 255. + 0.5) as u8 });
    };

    let draw_laser_mini = |p0: [f32; 3], p1: [f32; 3], width: f32, flash: f32, pal: Palette, phase: f32| {
        for roll in [0., 1.05] {
            set_fx(pal[0], 0.85, false);
            quad(beam_quad(s.eye, p0, p1, width, roll), UV_BEAM);
            set_fx(pal[1], 0.88, true);
            quad(beam_quad(s.eye, p0, p1, width * 0.72, roll), UV_BEAM);
            quad(beam_quad(s.eye, p0, p1, width * 0.95, roll + 0.35 * phase.sin()), UV_BOLT);
            set_fx(pal[2], 0.95, true);
            quad(beam_quad(s.eye, p0, p1, width * 0.34, roll), UV_BEAM);
        }
        if flash > 0. {
            set_fx(pal[1], 0.85, true);
            quad(billboard(s.eye, p0, flash, flash, phase * 0.7, 0.), UV_BURST);
            set_fx(pal[2], 0.95, true);
            quad(billboard(s.eye, p0, flash * 0.58, flash * 0.58, -phase, 0.), UV_BURST);
        }
    };

    let draw_shine_mini = |center: [f32; 3], rad: f32, pal: Palette, spin: f32, depth_split: f32| {
        let to_cam = norm(sub(s.eye, center));
        let back = sub(center, scale3(to_cam, depth_split));
        let front = add(center, scale3(to_cam, depth_split));
        set_fx(pal[0], 0.72, false);
        quad(billboard(s.eye, back, rad, rad, 0., spin * 0.35), UV_HEX_CORE);
        set_fx(pal[1], 0.46, true);
        quad(billboard(s.eye, center, rad * 0.90, rad * 0.90, 0., 0.72 + spin * 0.5), UV_HEX_RIM);
        set_fx(pal[1], 0.92, false);
        quad(billboard(s.eye, front, rad * 1.02, rad * 1.02, 0., spin * 0.25), UV_HEX_RIM);
        set_fx(pal[2], 0.85, true);
        quad(billboard(s.eye, front, rad * 1.02, rad * 1.02, 0., spin * 0.25), UV_HEX_RIM);
        quad(billboard(s.eye, front, rad * 0.46, rad * 0.46, spin * 1.3, 0.), UV_BURST);
    };

    let draw_fire_mini = |base_pos: [f32; 3], w: f32, h: f32, pal: Palette, phase: f32, back_bias: f32| {
        let to_cam = norm(sub(s.eye, base_pos));
        let c_mid = [base_pos[0], base_pos[1] + h * 0.48, base_pos[2]];
        let back = sub(c_mid, scale3(to_cam, back_bias));
        let front = add(c_mid, scale3(to_cam, back_bias * 0.75));
        let flutter = 0.08 * (phase * 2.3).sin();
        set_fx(pal[0], 0.82, false);
        quad(billboard(s.eye, back, w * 1.08, h * 0.56, flutter * 0.6, 0.), UV_FLAME);
        for side_s in [-1.0f32, 1.0] {
            let wing = [c_mid[0] + side_s * w * 0.52, c_mid[1] + h * 0.04, c_mid[2]];
            let roll = -side_s * (0.56 + 0.10 * (phase * 2.8 + side_s).sin());
            set_fx(pal[0], 0.72, false);
            quad(billboard(s.eye, wing, w * 0.72, h * 0.52, roll, side_s * 0.35), UV_FLAME);
            set_fx(pal[1], 0.76, true);
            quad(billboard(s.eye, wing, w * 0.58, h * 0.46, roll, side_s * 0.35), UV_FLAME);
        }
        set_fx(pal[1], 0.88, true);
        quad(billboard(s.eye, c_mid, w * 0.86, h * 0.52, -flutter, 0.35), UV_FLAME);
        set_fx(pal[2], 0.94, true);
        quad(billboard(s.eye, front, w * 0.54, h * 0.44, flutter * 1.2, 0.), UV_FLAME);
        for k in 0..4 {
            let u = ((phase * 0.32 + k as f32 * 0.25) % 1.0 + 1.0) % 1.0;
            let a = phase * 1.4 + k as f32 * 1.7;
            let sp = [base_pos[0] + a.cos() * w * (0.35 + 0.45 * u), base_pos[1] + h * (0.18 + 0.92 * u), base_pos[2] + a.sin() * w * 0.35];
            let sr = w * 0.24 * (1. - u * 0.65);
            quad(billboard(s.eye, sp, sr, sr, a, 0.), UV_BURST);
        }
    };

    let worn = s.worn[s.slot];
    if kind == 1 && steps {
        let m_slot = s.slot - SLOT_MOVES;
        if m_slot == 0 && blaster_idx(s.ck).is_some() {
            for &(idx, tree) in &s.tray_models {
                if Some(idx) == worn {
                    continue;
                }
                let Kind::Move { pal, .. } = s.compartments[s.slot][idx].kind else { continue };
                let muzzle = (*(*tree).child).child;
                let m = (*muzzle).mtx;
                let p0 = [m[0][3], m[1][3], m[2][3]];
                let dir = norm([m[0][2], m[1][2], m[2][2]]);
                let len = if at_hand(s, idx) { 2.35 + 0.22 * s.pulse.sin() } else { 2.05 };
                draw_laser_mini(add(p0, scale3(dir, 0.08)), add(p0, scale3(dir, len)), 0.40, 0.58, pal, s.pulse + idx as f32);
            }
        } else if m_slot == 2 && is_native_spacie(s.ck, m_slot) {
            for idx in s.tray_span.clone() {
                if Some(idx) == worn {
                    continue;
                }
                let Kind::Move { pal, .. } = s.compartments[s.slot][idx].kind else { continue };
                let (pos, size, _) = on_steps(s, idx);
                let boost = if at_hand(s, idx) { 1.08 + 0.05 * s.pulse.sin() } else { 1.0 };
                draw_fire_mini(pos, 1.28 * size * boost, 2.75 * size * boost, pal, s.pulse + idx as f32 * 1.1, 0.28);
            }
        } else if !is_native_spacie(s.ck, m_slot) {
            // each card's own effect, small: what equipping it brings
            use melee_gx::own_fx::{Drawing, Quad, CORNERS};
            for idx in s.tray_span.clone() {
                if Some(idx) == worn {
                    continue;
                }
                let Kind::Move { gx: colors, .. } = s.compartments[s.slot][idx].kind else { continue };
                let (pos, size, _) = on_steps(s, idx);
                let rad = 1.55 * size * if at_hand(s, idx) { 1.12 + 0.05 * s.pulse.sin() } else { 1.0 };
                let mut points = billboard(s.eye, pos, rad, rad, 0., 0.);
                points.reverse();
                let at = std::array::from_fn(|i| (points[i], CORNERS[i]));
                let age = (s.pulse * 10.) as u16 + idx as u16 * 7;
                melee_gx::own_fx::quad(melee_engine::gxbridge::shim(), &Quad { drawing: Drawing::Aura, colors, age, state: m_slot as u16, front: false, at });
            }
        } else {
            for idx in s.tray_span.clone() {
                if Some(idx) == worn {
                    continue;
                }
                let Kind::Move { pal, .. } = s.compartments[s.slot][idx].kind else { continue };
                let (pos, size, _) = on_steps(s, idx);
                let rad = 1.32 * size * if at_hand(s, idx) { 1.08 + 0.05 * s.pulse.sin() } else { 1.0 };
                let spin = if at_hand(s, idx) { (s.pulse * 0.6).sin() * 0.85 } else { (idx as f32 * 0.7 - 0.5).sin() * 0.45 };
                draw_shine_mini(pos, rad, pal, spin, 0.22);
            }
        }
    }

    // Live full-scale GPU shader demonstrations (using the exact VS fragment programs in own_fx.wgsl).
    use melee_gx::own_fx::{Drawing, Quad, CORNERS};
    let effect = |drawing, colors: [GxColor; 3], mut points: [[f32; 3]; 4], state, front| {
        if drawing != Drawing::Laser {
            points.reverse();
        }
        let at = std::array::from_fn(|i| (points[i], CORNERS[i]));
        melee_gx::own_fx::quad(melee_engine::gxbridge::shim(), &Quad { drawing, colors, age: s.demo_tick, state, front, at });
    };

    match s.demo {
        Some(Demo::Laser(pal, colors)) => {
            if (11..20).contains(&s.demo_tick) {
                let k = 1. - (s.demo_tick - 11) as f32 / 9.;
                gx::GXLoadTexObj(&mut tex, 0);
                set_fx(pal[1], 0.9 * k, true);
                quad(billboard(s.eye, s.muzzle_pos, 2.2 * k, 2.2 * k, s.pulse, 0.), UV_BURST);
                set_fx(pal[2], k, true);
                quad(billboard(s.eye, s.muzzle_pos, 1.3 * k, 1.3 * k, -s.pulse, 0.), UV_BURST);
            }
            if (11..37).contains(&s.demo_tick) {
                let u = (s.demo_tick - 11) as f32 / 25.;
                let head = 0.6 + 26.0 * u;
                let tail = (head - 10.5).max(0.15);
                let p0 = add(s.shot_origin, scale3(s.shot_dir, tail));
                let p1 = add(s.shot_origin, scale3(s.shot_dir, head));
                let fade = smooth(1.0, 0.80, u);
                let h = 0.44 * fade.max(0.35);
                let points = beam_quad(s.eye, sub(p0, scale3(s.shot_dir, 3. * h)), add(p1, scale3(s.shot_dir, 3. * h)), 3. * h, 0.);
                effect(Drawing::Laser, colors, points, (128. * (head - tail) / h) as u16, false);
            }
        }
        Some(Demo::Shine(_, colors)) => {
            let tick = s.demo_tick as f32;
            let scale_k = if s.demo_tick < 4 {
                0.55 + 0.15 * tick
            } else if s.demo_tick <= 32 {
                1.0 + 0.035 * (tick * 0.65).sin()
            } else {
                (1. - (tick - 32.) / 12.).clamp(0., 1.)
            };
            let center = [HOME, 5.15, 2.15];
            let r = 6.65 * scale_k;
            for front in [false, true] {
                effect(Drawing::Shine, colors, billboard(s.eye, center, r, r, 0., 0.), 0, front);
            }
        }
        Some(Demo::Fire(_, colors)) => {
            let tick = s.demo_tick as f32;
            let env = (smooth(0., 7., tick) * smooth(43., 34., tick)).clamp(0., 1.);
            let r = 8.8 * env;
            effect(Drawing::FireBird, colors, billboard(s.eye, [HOME, 8.7, 0.4], r, r, 0., 0.), 0, false);
        }
        Some(Demo::Aura(m_slot, _, colors)) => {
            let end = ((*s.acts.specials[m_slot].tree).frames as u16).clamp(32, 54) as f32;
            let tick = s.demo_tick as f32;
            let env = (smooth(0., 5., tick) * smooth(end, end - 8., tick)).clamp(0.15, 1.);
            let r = 6.9 * env;
            effect(Drawing::Aura, colors, billboard(s.eye, [HOME, 5.4, 2.2], r, r, 0., 0.), m_slot as u16, false);
        }
        _ => {}
    }

    gx::HSD_StateInvalidate(-1);
}

#[cfg(test)]
mod tests {
    use super::step_cursor;

    #[test]
    fn the_hand_leaves_to_the_left_and_turns_pages_to_the_right() {
        // 14 things: a full page, and a page of a row and two
        assert_eq!(step_cursor(14, 3, -1, 0), None);
        assert_eq!(step_cursor(14, 4, -1, 0), Some(3));
        assert_eq!(step_cursor(14, 5, 1, 0), Some(12));
        assert_eq!(step_cursor(14, 13, 1, 0), Some(3), "past the last thing of a short row");
        assert_eq!(step_cursor(14, 7, 0, 1), Some(10));
        assert_eq!(step_cursor(14, 11, 0, 1), Some(13), "a short row's nearest");
        assert_eq!(step_cursor(14, 1, 0, -1), Some(13), "up from the first page is the last");
        // one page: the right edge holds, up and down go round
        assert_eq!(step_cursor(5, 2, 1, 0), Some(2));
        assert_eq!(step_cursor(5, 4, 0, 1), Some(1));
        assert_eq!(step_cursor(5, 0, 0, -1), Some(3));
        assert_eq!(step_cursor(0, 0, 1, 1), Some(0));
    }
}
