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

mod bench;
mod clipboard;
mod cupboard;
mod editor;
mod modal;
mod prop_editor;
mod props_bake;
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
const HOME: f32 = -6.8;
const TRIP: u8 = 24;
const OUTFIT_TABS: [&str; 5] = ["HEAD", "BACK", "BODY", "LEGS", "SHOES"];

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
    notice: u8,
    saving: Option<Shoot>,
    getting: Option<Fetch>,
    bench: Bench,
    editor: Option<editor::Editor>,
    prop_editor: prop_editor::PropEditor,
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
    blaster_joints: [*mut HSD_Joint; 2], // [Falco, Fox]
    held_blasters: [Tree; 2],
    finish: Box<[u8]>,
    cupboard_tex: Box<[u8]>,
    move_tabs: Box<[u8]>,
    crt_tex: Box<[u8]>,
    tag: Box<[u8]>,
    /// The prompts' text and its texture; the open modal, and what its texture shows.
    bar: (String, Box<[u8]>),
    open: Option<modal::Open>,
    panel: (modal::Shown, Box<[u8]>),
    hud: *mut HSD_CObj,
    retired_tags: Vec<(u8, Box<[u8]>)>,
    retired_figs: Vec<(u8, Rc<mnfigure::Figure>)>,
    gloves: [Tree; 2],
    acts: Actions,
    demo: Option<Demo>,
    demo_tick: u16,
    muzzle_pos: [f32; 3],
    shot_origin: [f32; 3],
    shot_dir: [f32; 3],
    burst_y: f32,
    trip: u8,
    putting_back: bool,
    plain: Rc<mnfigure::Figure>,
    current: Rc<mnfigure::Figure>,
    fighter: Tree,
    compartments: [Vec<Item>; COMPARTMENTS],
    tray_models: Vec<(usize, Tree)>,
    tray_span: Range<usize>,
    tray_key: (usize, usize, usize),
    tray_pop: f32,
    slot: usize,
    cursors: [usize; COMPARTMENTS],
    worn: [Option<usize>; COMPARTMENTS],
    angle: f32,
    zoom: f32,
    pan: (f32, f32),
    eye: [f32; 3],
    pulse: f32,
    frame: f32,
    bench_focus: f32,
    cupboard_focus: f32,
    prop_anim_idx: usize,
    held: ((i32, i32), u32), // the main stick, as [`modal::stick_step`] keeps it
}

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

fn fighter_framing(fk: usize) -> (f32, f32) {
    if fk == 22 {
        return (0.71, 0.15);
    }
    let Some(shot) = TABLE.shot(fk, &Mix::default(), None) else { return (0.68, 0.15) };
    let foot_y = shot.at[1] - 0.26 * shot.half;
    let scale = (10.2 / shot.half.max(8.5)).clamp(0.42, 0.82);
    (scale, (0.16 - foot_y * scale).clamp(-0.25, 0.85))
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
        compartments[bucket].push(Item {
            name: def.name.to_string(),
            kind: Kind::Prop { id: def.id.to_string() },
            box4: [0.0, 0.0, -0.6, 0.6],
            scale: 1.0,
            angle: 0.35,
        });
    }
    for cp in props::glb_import::list_summaries() {
        compartments[SLOT_PROPS].push(Item {
            name: cp.name,
            kind: Kind::Prop { id: cp.id },
            box4: [0.0, 0.0, -0.6, 0.6],
            scale: 1.0,
            angle: 0.35,
        });
    }
    for (index, asm) in assemblies.iter().enumerate() {
        compartments[SLOT_SETS].push(Item {
            name: asm.name.clone(),
            kind: Kind::Assembly { index },
            box4: [0.0, 0.0, -0.6, 0.6],
            scale: 1.0,
            angle: 0.35,
        });
    }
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

fn rebuild_sets_compartment(s: &mut Room) {
    s.compartments[SLOT_SETS].clear();
    for (index, asm) in s.assemblies.iter().enumerate() {
        s.compartments[SLOT_SETS].push(Item {
            name: asm.name.clone(),
            kind: Kind::Assembly { index },
            box4: [0.0, 0.0, -0.6, 0.6],
            scale: 1.0,
            angle: 0.35,
        });
    }
    let len = s.compartments[SLOT_SETS].len();
    if len == 0 {
        s.cursors[SLOT_SETS] = 0;
    } else if s.cursors[SLOT_SETS] >= len {
        s.cursors[SLOT_SETS] = len - 1;
    }
    if s.slot == SLOT_SETS {
        s.tray_key = (usize::MAX, usize::MAX, usize::MAX);
        unsafe { sync_tray(s) };
        refresh_tag(s);
    }
}

fn save_current_assembly(s: &mut Room, subtree_only: bool) -> Result<String, String> {
    let Some(list) = s.roster_props.get(&s.fk).filter(|v| !v.is_empty()) else {
        return Err("No props placed on fighter".into());
    };
    let (base_name, props_to_save) = if subtree_only {
        let Some(root_id) = s.prop_editor.selected_id(list) else {
            return Err("Select a prop first".into());
        };
        let root_prop = list.iter().find(|p| p.id == root_id).unwrap();
        let pname = props::glb_import::lookup_name(&root_prop.prop).unwrap_or_else(|| "Prop".into());
        let sub = props::assembly::extract_subtree(list, root_id);
        (format!("{pname} Stack"), sub)
    } else {
        (format!("{} Set", cast_name(s.ck)), props::assembly::normalize_props(list))
    };
    let custom_count = s.assemblies.iter().filter(|a| !a.builtin).count() + 1;
    let name = format!("{base_name} #{custom_count}");
    let count = props_to_save.len();
    s.assemblies.push(Assembly { name: name.clone(), props: props_to_save, builtin: false });
    props::assembly::write_assemblies_file(&assemblies_file(), &s.assemblies)?;
    rebuild_sets_compartment(s);
    Ok(format!("Saved {name} ({count})"))
}

fn copy_share_code(s: &Room) -> Result<String, String> {
    // If browsing the SETS shelf outside the editor, copy the highlighted assembly directly!
    let (name, slice): (String, &[PropInstance]) = if !s.prop_editor.active && s.slot == SLOT_SETS {
        let cur = s.cursors[SLOT_SETS];
        let Some(asm) = s.assemblies.get(cur) else {
            return Err("No assembly selected".into());
        };
        (asm.name.clone(), &asm.props)
    } else {
        let Some(list) = s.roster_props.get(&s.fk).filter(|v| !v.is_empty()) else {
            return Err("No props to copy".into());
        };
        (format!("{} Look", cast_name(s.ck)), list.as_slice())
    };
    let code = props::assembly::encode_share_code(&name, slice);
    clipboard::set_text(&code)?;
    Ok(format!("Copied {} ({} props)", name, slice.len()))
}

unsafe fn paste_share_code(s: &mut Room) -> Result<String, String> {
    let raw = clipboard::get_text()?;
    let (name, decoded) = props::assembly::decode_share_code(&raw)?;
    let asm = Assembly { name: name.clone(), props: decoded, builtin: false };
    let count = asm.props.len();
    let list = s.roster_props.entry(s.fk).or_default();
    let first_idx = props::assembly::spawn_assembly(list, &asm)?;
    // Also remember pasted creations in the SETS shelf (avoiding exact duplicates).
    if !s.assemblies.iter().any(|a| a.name == asm.name && a.props == asm.props) {
        s.assemblies.push(asm);
        let _ = props::assembly::write_assemblies_file(&assemblies_file(), &s.assemblies);
        rebuild_sets_compartment(s);
    }
    sync_fighter_props(s);
    autosave(s);
    open_prop_editor(s, Some(first_idx));
    Ok(format!("Pasted {name} ({count})"))
}

fn retire_tex(list: &mut Vec<(u8, Box<[u8]>)>, old: Box<[u8]>) {
    if !old.is_empty() {
        list.push((8, old));
    }
}

fn replace_tag(s: &mut Room, next: Box<[u8]>) {
    let old = std::mem::replace(&mut s.tag, next);
    retire_tex(&mut s.retired_tags, old);
}

fn refresh_crt(s: &mut Room) {
    let move_slot = s.bench.slot;
    let worn_name = s.worn[SLOT_MOVES + move_slot]
        .and_then(|idx| s.compartments[SLOT_MOVES + move_slot].get(idx))
        .map(|it| it.name.as_str());
    let cur_props = s.roster_props.get(&s.fk).map_or(&[][..], Vec::as_slice);
    let prop_view = (s.prop_editor.active || s.slot >= SLOT_PROPS).then_some((&s.prop_editor, cur_props));
    let next = s.bench.paint_crt(s.ck, worn_name, s.editor.as_ref(), prop_view);
    let old = std::mem::replace(&mut s.crt_tex, next);
    retire_tex(&mut s.retired_tags, old);
}

fn sync_fighter_props(s: &Room) {
    let list = s.roster_props.get(&s.fk).cloned().unwrap_or_default();
    props::set_toy_box_props(s.fk, list);
}

fn open_prop_editor(s: &mut Room, select_idx: Option<usize>) {
    s.bench.editing = false;
    s.zoom = 0.;
    s.pan = (0., 0.);
    let list = s.roster_props.get(&s.fk).map_or(&[][..], Vec::as_slice);
    s.prop_editor.open(list, select_idx);
    refresh_crt(s);
    refresh_tag(s);
}

fn refresh_move_tabs(s: &mut Room) {
    let next = paint_move_tabs(s.ck);
    let old = std::mem::replace(&mut s.move_tabs, next);
    retire_tex(&mut s.retired_tags, old);
}

fn snapshot_current_worn(s: &Room) -> [String; SAVED_COMPARTMENTS] {
    std::array::from_fn(|i| s.worn[i].and_then(|idx| s.compartments[i].get(idx)).map_or_else(String::new, item_token))
}

unsafe fn apply_saved_tokens(s: &mut Room, tokens: &[String; SAVED_COMPARTMENTS]) {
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
    let _ = rebuild_worn(s, worn, None);
    s.cursors = worn.map(|w| w.unwrap_or(0));
}

unsafe fn switch_fighter(s: &mut Room, next_ck: usize) {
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
    let (fscale, fy) = fighter_framing(s.fk);
    s.fighter_scale = fscale;
    s.fighter_y = fy;
    ensure_disc_fighter(&mut s.disc, s.fk);
    s.acts = load_actions(s.ck, s.fk, &s.disc);
    let (plain, compartments) = match load_compartments(s.ck, s.fk, &s.mods, &s.have, &s.disc, &mut s.shelf, &s.bench, &s.assemblies) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("Toy Box: could not load {}: {e}", cast_name(s.ck));
            return leave();
        }
    };
    s.plain = plain.clone();
    s.current = plain;
    s.compartments = compartments;
    s.worn = [None; COMPARTMENTS];
    s.cursors = [0; COMPARTMENTS];
    s.prop_editor.reset_for_fighter(s.roster_props.get(&s.fk).map_or(&[][..], Vec::as_slice));
    if s.compartments[s.slot].is_empty() {
        s.slot = (0..COMPARTMENTS).find(|&i| !s.compartments[i].is_empty()).unwrap_or(SLOT_MOVES);
    }
    if let Some(tokens) = s.roster_worn.get(&s.ck).cloned() {
        apply_saved_tokens(s, &tokens);
    } else {
        start_demo(s, None);
    }
    s.tray_key = (usize::MAX, usize::MAX, usize::MAX);
    s.tray_pop = 1.0;
    let bslot = s.bench.slot;
    let cur_item = s.worn[SLOT_MOVES + bslot].and_then(|idx| s.compartments[SLOT_MOVES + bslot].get(idx)).cloned();
    s.bench.sync_from_slot(s.ck, bslot, cur_item.as_ref());
    sync_tray(s);
    refresh_move_tabs(s);
    refresh_tag(s);
    refresh_crt(s);
}

/// What the fighters wear is kept as it changes: there is nothing to lose by leaving.
fn autosave(s: &mut Room) {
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
    let bases = SPOTS.map(|[x, y, z]| {
        let b = jobj::HSD_JObjLoadJoint(stand);
        pose(b, x, y, z, 0.45, 0.);
        b
    });
    // Authentic Melee disc items dressing the bedroom tabletop around the Workbench, Toy Box, and Prop Cupboard.
    let top_star = cupboard::pediment_top();
    let ambient_specs: [(&CStr, &CStr, [f32; 3], f32, f32); 7] = [
        (c"TyBox.dat", c"ToyBoxModel_TopN_joint", [-24.2, -2.01, -4.6], 0.44, 0.28),
        (c"TyDosei.dat", c"ToyDoseisanModel_TopN_joint", [-24.0, 4.62, -4.4], 0.24, 0.45),
        (c"TyBaritm.dat", c"ToyBarrelitemModel_TopN_joint", [-25.8, -1.14, 2.4], 0.36, -0.35),
        (c"TyCupsul.dat", c"ToyCapsuleModel_TopN_joint", [-22.2, -1.47, 4.4], 0.22, 0.65),
        (c"TyMsBall.dat", c"ToyMonsterballModel_TopN_joint", [12.2, -1.16, 4.8], 0.28, -0.40),
        (c"TySndbag.dat", c"ToySandbagModel_TopN_joint", [26.0, -0.99, 2.0], 0.36, -0.55),
        (c"TyStar.dat", c"ToyStarModel_TopN_joint", [top_star[0], top_star[1] - 0.10, top_star[2]], 0.20, cupboard::CUPBOARD_YAW),
    ];
    let mut ambient = Vec::with_capacity(ambient_specs.len());
    for (file, sym, [ax, ay, az], sc, ang) in ambient_specs {
        if let Some(j) = try_model(file, sym) {
            let tree = jobj::HSD_JObjLoadJoint(j);
            pose(tree, ax, ay, az, sc, ang);
            ambient.push(tree);
        }
    }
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
    let (fighter_scale, fighter_y) = fighter_framing(fk);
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
    let fighter = plain.bodies[0].stand(0.);
    ink(fk, fighter);
    let current = plain.clone();
    let css = model::<mncharsel::MnSelectChrDataTable>(c"MnSlChr.usd", c"MnSelectChrDataTable");
    let gloves = [0., 1.].map(|frame| mncharsel::glove(&(*css).models.hand, frame));
    let cam = cobj::HSD_CObjAlloc();
    cobj::HSD_CObjSetViewport(cam, &_HSD_RectS16 { xmin: 0, xmax: 640, ymin: 0, ymax: 480 });
    cobj::HSD_CObjSetScissor(cam, &_Scissor { left: 0, right: 640, top: 0, bottom: 480 });
    cobj::HSD_CObjSetNear(cam, 0.5);
    cobj::HSD_CObjSetFar(cam, 1600.0);
    cobj::HSD_CObjSetPerspective(cam, 32.0, 4.0 / 3.0);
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
        notice: 0,
        saving: None,
        getting: None,
        bench,
        editor: None,
        prop_editor: prop_editor::PropEditor::default(),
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
        blaster_joints,
        held_blasters,
        finish: finish(),
        cupboard_tex: cupboard::paint_texture(),
        move_tabs: paint_move_tabs(ck),
        crt_tex: Box::new([]),
        tag: Box::new([]),
        bar: Default::default(),
        open: None,
        panel: Default::default(),
        hud,
        retired_tags: Vec::new(),
        retired_figs: Vec::new(),
        gloves,
        acts,
        demo: None,
        demo_tick: 0,
        muzzle_pos: [HOME + 2.5, 7.2, 4.5],
        shot_origin: [HOME + 2.5, 7.2, 4.5],
        shot_dir: [0.7, 0., 0.7],
        burst_y: 8.2,
        trip: 0,
        putting_back: false,
        plain,
        current,
        fighter,
        compartments,
        tray_models: Vec::new(),
        tray_span: 0..0,
        tray_key: (usize::MAX, usize::MAX, usize::MAX),
        tray_pop: 0.,
        slot: 0,
        cursors: [0; COMPARTMENTS],
        worn: [None; COMPARTMENTS],
        angle: 0.52,
        zoom: 0.,
        pan: (0., 0.),
        eye: [3.7, 14.4, 40.],
        pulse: 0.,
        frame: 0.,
        bench_focus: 0.,
        cupboard_focus: 0.,
        prop_anim_idx: 0,
        held: ((0, 0), 0),
    });
    if state.compartments[state.slot].is_empty() {
        state.slot = (0..COMPARTMENTS).find(|&i| !state.compartments[i].is_empty()).unwrap_or(SLOT_MOVES);
    }
    if let Some(tokens) = state.roster_worn.get(&ck).cloned() {
        apply_saved_tokens(&mut state, &tokens);
    }
    let cur_m0 = state.worn[SLOT_MOVES].and_then(|idx| state.compartments[SLOT_MOVES].get(idx)).cloned();
    state.bench.sync_from_slot(ck, 0, cur_m0.as_ref());
    state.prop_editor.reset_for_fighter(state.roster_props.get(&fk).map_or(&[][..], Vec::as_slice));
    sync_tray(&mut state);
    refresh_tag(&mut state);
    refresh_crt(&mut state);
    if !missing(&state).is_empty() {
        replace_tag(&mut state, paint_tag("START: Get outfits", false, false, None));
        state.notice = 240;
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
    for tree in s.ambient.drain(..) {
        jobj::HSD_JObjRemoveAll_ptr(tree);
    }
    for hb in s.held_blasters {
        jobj::HSD_JObjRemoveAll_ptr(hb);
    }
    for buf in [&s.finish, &s.cupboard_tex, &s.move_tabs, &s.crt_tex, &s.tag, &s.bar.1, &s.panel.1] {
        if !buf.is_empty() {
            melee_engine::gxbridge::unregister_host_range(buf.as_ptr(), buf.len());
        }
    }
    for (_, old) in s.retired_tags.drain(..) {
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

fn refresh_tag(s: &mut Room) {
    let items = &s.compartments[s.slot];
    let cursor = s.cursors[s.slot].min(items.len().saturating_sub(1));
    let piece_name = items.get(cursor).map_or("Empty", |it| it.name.as_str());
    let label = if s.slot >= SLOT_PROPS {
        let count = s.roster_props.get(&s.fk).map_or(0, Vec::len);
        let shelf = ["Props", "Melee Items", "Shapes", "Saved Sets"][(s.slot - SLOT_PROPS).min(3)];
        format!("{shelf} ({count}) • {piece_name}")
    } else if s.slot >= SLOT_MOVES {
        format!("{} • {}", cast_move(s.ck, s.slot - SLOT_MOVES), piece_name)
    } else {
        piece_name.to_string()
    };
    let worn = s.slot < SLOT_PROPS && s.worn[s.slot] == Some(cursor) && !items.is_empty();
    let pages = items.len().div_ceil(9).max(1);
    let page = cursor / 9 + 1;
    let next = paint_tag(&label, worn, s.slot >= SLOT_MOVES, (pages > 1).then_some((page, pages)));
    replace_tag(s, next);
}

fn move_colors_for(s: &Room, move_slot: usize) -> (Palette, [GxColor; 3]) {
    if s.bench.editing && s.bench.slot == move_slot {
        return (tune_palette(s.bench.live), tune_gx(s.bench.live));
    }
    if let Some(it) = s.worn[SLOT_MOVES + move_slot].and_then(|idx| s.compartments[SLOT_MOVES + move_slot].get(idx)) {
        if let Kind::Move { pal, gx, .. } = it.kind {
            return (pal, gx);
        }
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

unsafe fn rebuild_worn(s: &mut Room, worn: [Option<usize>; COMPARTMENTS], demo: Option<Demo>) -> Result<(), String> {
    let pieces: [Option<Have>; 5] = std::array::from_fn(|i| {
        worn[i].and_then(|idx| s.compartments[i].get(idx)).and_then(|it| match &it.kind {
            Kind::Piece { have, .. } => Some(have.clone()),
            Kind::Move { .. } | Kind::Prop { .. } | Kind::Assembly { .. } => None,
        })
    });
    let next = if pieces.iter().all(Option::is_none) {
        s.plain.clone()
    } else {
        s.shelf.figure(&s.mods, &[(s.fk, Costume::Pieces(pieces))], &mut |name| s.disc.get(name).cloned())?.figure()
    };
    s.worn = worn;
    let old = std::mem::replace(&mut s.current, next);
    s.retired_figs.push((8, old));
    start_demo(s, demo);
    Ok(())
}

unsafe fn equip(s: &mut Room, choice: Option<usize>) {
    if s.slot < SLOT_MOVES {
        let mut worn = s.worn;
        worn[s.slot] = choice;
        if let Err(e) = rebuild_worn(s, worn, choice.map(|_| Demo::Landing)) {
            eprintln!("Closet mix failed: {e}");
            replace_tag(s, paint_tag("Cannot combine those pieces", false, false, None));
            s.notice = 85;
            return;
        }
    } else {
        let m = s.slot - SLOT_MOVES;
        s.worn[s.slot] = choice;
        let cur_item = choice.and_then(|idx| s.compartments[s.slot].get(idx)).cloned();
        s.bench.sync_from_slot(s.ck, m, cur_item.as_ref());
        refresh_crt(s);
        if choice.is_some() {
            let d = move_demo_for(s, m);
            start_demo(s, Some(d));
        }
    }
    refresh_tag(s);
    autosave(s);
}

unsafe extern "C" fn step(g: *mut HSD_GObj) {
    let s = &mut *(*g).user_data.cast::<Room>();
    s.retired_tags.retain_mut(|(t, bytes)| {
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
    if s.notice > 0 {
        s.notice -= 1;
        if s.notice == 0 {
            refresh_tag(s);
        }
    }
    if let Some((t, _)) = &mut s.bench.status {
        *t -= 1;
        if *t == 0 {
            s.bench.status = None;
            refresh_crt(s);
        }
    }
    if let Some((t, _)) = &mut s.prop_editor.status {
        *t -= 1;
        if *t == 0 {
            s.prop_editor.status = None;
            refresh_crt(s);
        }
    }
    if let Some(pad) = controller::HSD_PadCopyStatus.into_iter().find(|p| p.err == 0) {
        if s.saving.is_none() {
            controls(s, pad);
        }
    }
    shoot(s);
    fetch(s);
    modal::repaint(s);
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
        let text = format!("Getting outfits: {} left", lacks.len());
        replace_tag(s, paint_tag(end.unwrap_or(&text), false, false, None));
        s.notice = 90;
    }
    if let Some(end) = end {
        (h.close)();
        s.getting = None;
        replace_tag(s, paint_tag(end, lacks.is_empty(), false, None));
        s.notice = 150;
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

fn step_cursor(total: usize, cursor: usize, left: bool, right: bool, up: bool, down: bool) -> usize {
    if total == 0 {
        return 0;
    }
    let pages = total.div_ceil(9);
    let mut page = cursor / 9;
    let cell = cursor % 9;
    let mut row = cell / 3;
    let mut col = cell % 3;
    let page_len = |p: usize| (total - p * 9).min(9);
    if left || right {
        let len = page_len(page);
        let row_len = len.saturating_sub(row * 3).min(3).max(1);
        if right {
            if col + 1 < row_len {
                col += 1;
            } else if pages > 1 {
                page = (page + 1) % pages;
                col = 0;
            } else {
                col = 0;
            }
        } else if col > 0 {
            col -= 1;
        } else if pages > 1 {
            page = (page + pages - 1) % pages;
            let nlen = page_len(page);
            col = nlen.saturating_sub(row * 3).min(3).saturating_sub(1);
        } else {
            col = row_len - 1;
        }
    }
    let len = page_len(page);
    if row * 3 + col >= len {
        row = (len - 1) / 3;
        col = (len - 1) % 3;
    }
    if up || down {
        let col_rows = (0..3).filter(|&r| r * 3 + col < len).count().max(1);
        row = (row + col_rows + down as usize - up as usize) % col_rows;
    }
    (page * 9 + row * 3 + col).min(total - 1)
}

unsafe fn workshop_controls(s: &mut Room, press: i32, dx: i32, dy: i32) {
    if press & HSD_PAD_B != 0 {
        hsd::sfxBack();
        s.bench.editing = false;
        start_demo(s, None);
        refresh_crt(s);
        refresh_tag(s);
        return;
    }
    if press & (HSD_PAD_L | HSD_PAD_R) != 0 {
        hsd::sfxMove();
        let next_m = (s.bench.slot + if press & HSD_PAD_R != 0 { 1 } else { 3 }) % 4;
        s.slot = SLOT_MOVES + next_m;
        let cur_item = s.worn[s.slot].and_then(|idx| s.compartments[s.slot].get(idx)).cloned();
        s.bench.sync_from_slot(s.ck, next_m, cur_item.as_ref());
        sync_tray(s);
        refresh_tag(s);
        refresh_crt(s);
        let d = move_demo_for(s, next_m);
        start_demo(s, Some(d));
        return;
    }
    if dy != 0 {
        hsd::sfxMove();
        s.bench.field = (s.bench.field as i32 + 7 + dy) as usize % 7;
        refresh_crt(s);
        return;
    }
    if dx != 0 {
        hsd::sfxMove();
        let shapes = bench::shape_names(s.ck, s.bench.slot).len() as i32;
        let n = [shapes, 12, 12, 9, 9, 9, 9][s.bench.field];
        s.bench.live[s.bench.field] = (s.bench.live[s.bench.field] as i32 + n + dx).rem_euclid(n) as u8;
        refresh_crt(s);
        let d = move_demo_for(s, s.bench.slot);
        start_demo(s, Some(d));
        return;
    }
    if press & HSD_PAD_A != 0 {
        mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
        let m = s.bench.slot;
        let tray_slot = SLOT_MOVES + m;
        let tune = s.bench.live;
        let tok = format!("tune:{}", encode_tune(tune));
        let (_, cname) = s.bench.add_or_update_custom(s.ck, m, tune);
        let idx = if let Some(pos) = s.compartments[tray_slot].iter().position(|it| item_token(it) == tok) {
            pos
        } else {
            let (box4, scale, angle) = move_item_bounds(s.ck, m);
            s.compartments[tray_slot].push(Item {
                name: cname.clone(),
                kind: Kind::Move { pal: tune_palette(tune), gx: tune_gx(tune), tune: Some(tune), token: tok },
                box4,
                scale,
                angle,
            });
            s.tray_key = (usize::MAX, usize::MAX, usize::MAX);
            s.compartments[tray_slot].len() - 1
        };
        s.slot = tray_slot;
        s.cursors[tray_slot] = idx;
        s.worn[tray_slot] = Some(idx);
        s.bench.status = Some((85, format!("Minted '{cname}' to Toy Box!")));
        autosave(s);
        sync_tray(s);
        refresh_tag(s);
        refresh_crt(s);
        let d = move_demo_for(s, m);
        start_demo(s, Some(d));
    }
}

unsafe fn open_workshop(s: &mut Room) {
    s.bench.editing = true;
    s.zoom = 0.;
    s.pan = (0., 0.);
    let m = if s.slot >= SLOT_MOVES { s.slot - SLOT_MOVES } else { s.bench.slot };
    let source_item = if s.slot >= SLOT_MOVES {
        s.compartments[s.slot].get(s.cursors[s.slot]).cloned()
    } else {
        s.worn[SLOT_MOVES + m].and_then(|idx| s.compartments[SLOT_MOVES + m].get(idx)).cloned()
    };
    s.bench.sync_from_slot(s.ck, m, source_item.as_ref());
    refresh_crt(s);
    let d = move_demo_for(s, m);
    start_demo(s, Some(d));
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
    if s.trip != 0 {
        return;
    }
    let press = pad.trigger as i32;
    let (sx, sy) = modal::stick_step(&mut s.held, pad.stickX, pad.stickY);
    let (right, left, up, down) = (sx > 0, sx < 0, sy > 0, sy < 0);

    if let Some(editor) = &mut s.editor {
        let (ex, ey) = (sx, -sy);
        if ex != 0 || ey != 0 || press & EDITOR_BUTTONS != 0 {
            if editor.controls(press, ex, ey) {
                s.editor = None;
                hsd::sfxBack();
            } else {
                hsd::sfxMove();
            }
            refresh_crt(s);
        }
        return;
    }
    if modal::controls(s, press, sx, sy) {
        return;
    }
    if s.prop_editor.active {
        // C-stick still orbits & zooms around the fighter while editing props!
        if pad.subStickX.unsigned_abs() > 18 {
            s.angle += pad.nml_subStickX * 0.065;
        }
        let vertical = if pad.subStickY.unsigned_abs() > 22 { pad.nml_subStickY } else { 0. };
        s.zoom = (s.zoom + 0.028 * vertical.clamp(-1., 1.)).clamp(-0.65, 1.);

        // Poll mouse cursor/left-click for instant click-on-fighter surface snapping!
        let mouse = melee_platform::main_loop::poll_mouse_snap();
        if mouse.moved || mouse.left_clicked {
            s.prop_editor.snap_ndc = [mouse.ndc_x.clamp(-0.98, 0.98), mouse.ndc_y.clamp(-0.98, 0.98)];
        }
        let prev_sock = s.prop_editor.snap_hit.map(|h| h.socket);
        let want_ray = s.prop_editor.mode == prop_editor::EditMode::Snap || mouse.moved || mouse.left_clicked;
        if want_ray {
            let view = (*s.cam).view_mtx;
            s.prop_editor.snap_hit = props::snap::raycast_fighter(
                s.fk,
                s.fighter,
                &view,
                32.0,
                4.0 / 3.0,
                s.prop_editor.snap_ndc[0],
                s.prop_editor.snap_ndc[1],
            );
        } else {
            s.prop_editor.snap_hit = None;
        }
        let mut mouse_changed = false;
        let mut mouse_repaint = prev_sock != s.prop_editor.snap_hit.map(|h| h.socket);
        if mouse.left_clicked {
            if let (Some(prof), Some(hit)) = (props::profile::by_fk(s.fk), s.prop_editor.snap_hit) {
                let list = s.roster_props.entry(s.fk).or_default();
                if s.prop_editor.apply_surface_hit(prof, list, hit) {
                    mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
                    mouse_changed = true;
                    mouse_repaint = true;
                }
            }
        }

        if let Some(prof) = props::profile::by_fk(s.fk) {
            let list = s.roster_props.entry(s.fk).or_default();
            let (changed, repaint, closed) = s.prop_editor.controls(
                prof,
                list,
                press,
                pad.button as i32,
                pad.nml_stickX,
                pad.nml_stickY,
                sx,
                sy,
            );
            let changed = changed || mouse_changed;
            let repaint = repaint || mouse_repaint;
            if list.is_empty() {
                s.roster_props.remove(&s.fk);
            }
            if closed {
                hsd::sfxBack();
                autosave(s);
                refresh_crt(s);
                refresh_tag(s);
            } else {
                if changed {
                    sync_fighter_props(s);
                    if let Err(e) = props::save::write_file(&props_file(), &s.roster_props) {
                        eprintln!("Toy Box props: {e}");
                    }
                }
                if repaint {
                    refresh_crt(s);
                    refresh_tag(s);
                }
            }
        }
        return;
    }
    if s.bench.editing {
        workshop_controls(s, press, sx, -sy);
        return;
    }

    let tab_l = press & HSD_PAD_L != 0;
    let tab_r = press & HSD_PAD_R != 0;
    if tab_l || tab_r {
        hsd::sfxMove();
        for _ in 0..COMPARTMENTS {
            s.slot = (s.slot + COMPARTMENTS + tab_r as usize - tab_l as usize) % COMPARTMENTS;
            if !s.compartments[s.slot].is_empty() {
                break;
            }
        }
        if s.slot >= SLOT_PROPS {
            refresh_crt(s);
        } else if s.slot >= SLOT_MOVES {
            let m = s.slot - SLOT_MOVES;
            let cur_item = s.worn[s.slot].and_then(|idx| s.compartments[s.slot].get(idx)).cloned();
            s.bench.sync_from_slot(s.ck, m, cur_item.as_ref());
            refresh_crt(s);
        }
        s.tray_pop = 1.0;
        sync_tray(s);
        refresh_tag(s);
    }

    let total = s.compartments[s.slot].len();
    if left || right || up || down {
        let next = step_cursor(total, s.cursors[s.slot], left, right, up, down);
        if next != s.cursors[s.slot] {
            hsd::sfxMove();
            s.cursors[s.slot] = next;
            sync_tray(s);
            refresh_tag(s);
        }
    }
    if press & HSD_PAD_A != 0 && total > 0 {
        if s.slot >= SLOT_PROPS {
            let cur = s.cursors[s.slot];
            let kind = s.compartments[s.slot][cur].kind.clone();
            match kind {
                Kind::Prop { id } => {
                    let list = s.roster_props.entry(s.fk).or_default();
                    match s.prop_editor.add_prop(list, &id) {
                        Ok(idx) => {
                            mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
                            sync_fighter_props(s);
                            autosave(s);
                            open_prop_editor(s, Some(idx));
                        }
                        Err(e) => {
                            hsd::sfxBack();
                            replace_tag(s, paint_tag(&e, false, false, None));
                            s.notice = 110;
                        }
                    }
                }
                Kind::Assembly { index } => {
                    if let Some(asm) = s.assemblies.get(index).cloned() {
                        let list = s.roster_props.entry(s.fk).or_default();
                        match props::assembly::spawn_assembly(list, &asm) {
                            Ok(idx) => {
                                mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
                                sync_fighter_props(s);
                                autosave(s);
                                open_prop_editor(s, Some(idx));
                                s.prop_editor.push_status(format!("Spawned {}", asm.name));
                                refresh_crt(s);
                            }
                            Err(e) => {
                                hsd::sfxBack();
                                replace_tag(s, paint_tag(&e, false, false, None));
                                s.notice = 110;
                            }
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        mncharsel::ext::lbAudioAx_800237A8(0xB8, 0x7F, 0x40);
        let cur = s.cursors[s.slot];
        s.putting_back = s.worn[s.slot] == Some(cur);
        if s.slot < SLOT_MOVES {
            s.burst_y = [9.8, 7.6, 7.0, 4.0, 1.9][s.slot];
        }
        s.trip = TRIP + if s.putting_back { 13 } else { 5 };
        s.zoom = 0.;
        s.pan = (0., 0.);
    }

    if s.trip == 0 {
        if press & HSD_PAD_Z != 0 {
            s.zoom = 0.;
            s.pan = (0., 0.);
        }
        if pad.subStickX.unsigned_abs() > 18 {
            s.angle += pad.nml_subStickX * 0.065;
        }
        let held = |key| if pad.button as i32 & key != 0 { 1.0 } else { 0.0 };
        let vertical = if pad.subStickY.unsigned_abs() > 22 { pad.nml_subStickY } else { 0. };
        s.zoom = (s.zoom + 0.028 * vertical.clamp(-1., 1.)).clamp(-0.65, 1.);
        let step = 0.28 * (1. - 0.5 * s.zoom);
        let (bx, by) = (HOME + 7.2 * (1. - s.zoom), 6.6 + 3.6 * s.zoom);
        s.pan.0 = (s.pan.0 + step * (held(HSD_PAD_DPADRIGHT) - held(HSD_PAD_DPADLEFT))).clamp(-16.5 - bx, 11.5 - bx);
        s.pan.1 = (s.pan.1 + step * (held(HSD_PAD_DPADUP) - held(HSD_PAD_DPADDOWN))).clamp(2.2 - by, 14.5 - by);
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

fn item_arc(s: &Room, idx: usize) -> ([f32; 3], f32, f32, f32) {
    let item = &s.compartments[s.slot][idx];
    let spot = SPOTS[idx % 9];
    let [cx, cz, ymin, _] = item.box4;
    let chosen = s.cursors[s.slot] == idx;
    let u = 1. - s.trip.min(TRIP) as f32 / TRIP as f32;
    let travel = if s.trip == 0 || s.trip > TRIP || !chosen {
        0.
    } else if s.putting_back {
        1. - u
    } else {
        u
    };
    let e = ease(travel);
    let pop = s.tray_pop * s.tray_pop * 0.38;
    let stand_a = if chosen { item.angle + 0.28 * (0.5 * s.pulse).sin() } else { item.angle };
    let (sa0, ca0) = stand_a.sin_cos();
    let ds = item.scale;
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
    let stand_x = spot[0] - ds * (cx * ca0 + cz * sa0);
    let stand_y = spot[1] + perch - ds * ymin + pop;
    let stand_z = spot[2] - if s.slot >= SLOT_MOVES && !is_blaster { 0.12 } else { 0.35 } - ds * (-cx * sa0 + cz * ca0);
    let lift = if chosen { 0.32 + 0.1 * s.pulse.sin() } else { 0. };
    let (dest_y, dest_z, dest_scale) = if is_blaster {
        (6.4, 2.2, 0.66)
    } else if is_flame {
        (3.8, 2.1, 1.85)
    } else if s.slot >= SLOT_MOVES {
        (5.2, 2.2, 2.1)
    } else {
        (s.fighter_y, 2.0, s.fighter_scale)
    };
    let size = mix(ds, dest_scale, travel);
    let tx = mix(stand_x, HOME, e);
    let ty = mix(stand_y + lift, dest_y, e) + 11. * travel * (1. - travel);
    let tz = mix(stand_z, dest_z, e);
    let turn = (s.angle - stand_a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    ([tx, ty, tz], size, stand_a + e * turn, travel)
}

unsafe fn animate_room(s: &mut Room) {
    if !s.prop_editor.pose_frozen {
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

    if s.trip > 0 {
        s.trip -= 1;
        if s.putting_back && s.trip == TRIP {
            equip(s, None);
        }
        if s.trip == 0 {
            if !s.putting_back {
                equip(s, Some(s.cursors[s.slot]));
            }
            mncharsel::ext::lbAudioAx_800237A8(0xB7, 0x7F, 0x40);
        }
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

    let bench_on = s.bench.editing || s.prop_editor.active;
    let cupboard_on = s.slot >= SLOT_PROPS && !bench_on;
    s.bench_focus = (s.bench_focus + if bench_on { 1. / 16. } else { -1. / 16. }).clamp(0., 1.);
    s.cupboard_focus = (s.cupboard_focus + if cupboard_on { 1. / 16. } else { -1. / 16. }).clamp(0., 1.);
    s.tray_pop = (s.tray_pop - 1. / 9.).max(0.);
    let wb = ease(s.bench_focus);
    let cb = ease(s.cupboard_focus);
    s.pulse = (s.pulse + 0.13) % (2. * std::f32::consts::TAU);

    // Three smooth camera focuses: Toy Box (default), FX/Prop Workbench (left), Prop Cupboard (right).
    let base_x = mix(HOME + 6.9 * (1. - s.zoom) + s.pan.0, 9.2 + s.pan.0, cb);
    let base_y = mix(6.6 + 3.6 * s.zoom + s.pan.1, 6.4 + 2.4 * s.zoom + s.pan.1, cb);
    let base_z = mix(40.5 - 20. * s.zoom, 45.0 - 18. * s.zoom, cb);
    let x = mix(base_x, -11.5, wb);
    let y = mix(base_y, 6.3, wb);
    let z = mix(base_z, 33.4 - 12. * s.zoom, wb);
    let eye_dx = mix(mix(3.2, -1.6, cb), -0.4, wb);
    let eye_dy = mix(mix(7.6 - 5.6 * s.zoom, 5.0 - 3.0 * s.zoom, cb), 3.6, wb);
    s.eye = [x + eye_dx, y + eye_dy, z];
    cobj_world::HSD_CObjSetInterest(s.cam, &mut Vec3 { x, y, z: mix(mix(1.0, -1.5, cb), 0.8, wb) });
    cobj_world::HSD_CObjSetEyePosition(s.cam, &mut Vec3 { x: s.eye[0], y: s.eye[1], z: s.eye[2] });

    let is_blaster = s.slot == SLOT_MOVES && blaster_idx(s.ck).is_some();
    for &(idx, tree) in &s.tray_models {
        let ([tx, ty, tz], size, cur_a, travel) = item_arc(s, idx);
        pose(tree, tx, ty, tz, size, cur_a);
        if is_blaster {
            hsd::HSD_JObjSetRotationX(tree, -0.24 * (1. - ease(travel)));
            mark_dirty(tree);
            jobj::HSD_JObjSetupMatrix((*(*tree).child).child);
        }
    }
    let cursor = s.cursors[s.slot];
    if s.tray_span.contains(&cursor) {
        let hand = s.gloves[(s.trip != 0) as usize];
        if s.slot >= SLOT_PROPS {
            let spot = cupboard::cubby_spot(cursor % 9);
            pose(hand, spot[0] - 1.55 + 0.12 * s.pulse.sin(), spot[1] + 0.45, spot[2] + 2.4, 0.28, 0.);
            hsd::HSD_JObjSetRotationZ(hand, -0.45);
        } else {
            let item = &s.compartments[s.slot][cursor];
            let spot = SPOTS[cursor % 9];
            let [cx, cz, ymin, ymax] = item.box4;
            let ([tx, ty, tz], size, cur_a, _) = item_arc(s, cursor);
            if s.trip == 0 {
                pose(hand, spot[0] - 2.05 + 0.13 * s.pulse.sin(), spot[1] + 2.75, spot[2] + 2.2, 0.28, 0.);
                hsd::HSD_JObjSetRotationZ(hand, -0.45);
            } else {
                let (sa, ca) = cur_a.sin_cos();
                let wx = tx + size * (cx * ca + cz * sa);
                let wz = tz + size * (-cx * sa + cz * ca);
                let wy_grip = ty + size * (0.25 * ymin + 0.75 * ymax);
                pose(hand, wx + 1.15, wy_grip, wz + 2.7, 0.32, 0.);
                hsd::HSD_JObjSetRotationZ(hand, 2.6);
            }
        }
        hsd::HSD_JObjSetRotationX(hand, 0.);
    }
}

unsafe extern "C" fn draw(g: *mut HSD_GObj, _: isize) {
    let s = &*(*g).user_data.cast::<Room>();
    if cobj::HSD_CObjSetCurrent(s.cam) {
        lobj::HSD_LObj_803668EC(s.lights);
        lobj::HSD_LObjSetupInit(s.cam);
        let worn = s.worn[s.slot];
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
            if let Some(gun) = held_gun {
                show(gun);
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
        if let Some(cur_props) = s.roster_props.get(&s.fk) {
            props::render::draw_on_jobj_tree(s.fk, s.fighter, &view, cur_props, s.prop_editor.gizmo(cur_props));
        }
        if s.prop_editor.active {
            if let Some(hit) = s.prop_editor.snap_hit {
                props::render::draw_snap_reticle(&view, &hit, s.pulse);
            }
        }
        toy_box(s);
        // Draw 3D prop / composite assembly miniatures inside the Prop Cupboard cubbies (always visible!)
        let cupboard_slot = if s.slot >= SLOT_PROPS { s.slot } else { SLOT_PROPS };
        let cupboard_cursor = s.cursors[cupboard_slot];
        let cpage = cupboard_cursor / 9;
        let citems = &s.compartments[cupboard_slot];
        let cstart = cpage * 9;
        let cend = (cstart + 9).min(citems.len());
        for idx in cstart..cend {
            let [sx, sy, sz] = cupboard::cubby_spot(idx % 9);
            let chosen = s.slot == cupboard_slot && cupboard_cursor == idx;
            let lift = if chosen { 0.22 + 0.08 * s.pulse.sin() } else { 0.0 };
            let yaw = if chosen { s.pulse * 0.55 } else { cupboard::CUPBOARD_YAW + 0.35 + idx as f32 * 0.5 };
            match &citems[idx].kind {
                Kind::Prop { id } => {
                    if let Some(def) = props::registry::by_id(id) {
                        props::render::draw_pedestal_prop(def, &view, [sx, sy + lift, sz], 1.10, yaw, [255, 255, 255, 255]);
                    } else {
                        props::render::draw_pedestal_custom(id, &view, [sx, sy + lift, sz], 1.10, yaw, [255, 255, 255, 255]);
                    }
                }
                Kind::Assembly { index } => {
                    if let Some(asm) = s.assemblies.get(*index) {
                        props::render::draw_assembly_miniature(asm, &view, [sx, sy + lift, sz], 1.12, yaw);
                    }
                }
                _ => {}
            }
        }
        if !s.tray_span.is_empty() && !s.bench.editing && !s.prop_editor.active && (s.trip == 0 || !s.putting_back || s.trip <= TRIP) {
            for i in 0..3 {
                jobj::HSD_JObjDispAll(s.gloves[(s.trip != 0) as usize], null(), gobj::HSD_GObj_80390EB8(i), 0);
            }
        }
        cobj::HSD_CObjEndCurrent();
    }
    modal::draw(s);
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
    // Row 4 (y = 246): PROPS tab in emerald/gold to distinguish from outfits and specials.
    let y = 6. + 60. * 4.;
    c.round_box(8., y, 236., 54., 11., 0xe4fff3ff, 0x14583aff, 4.);
    c.round_box(14., y + 6., 224., 42., 7., 0x5af4b0ff, 0xffffffd0, 2.);
    let st = TextStyle { bold: 2.0, shear: 0.10, ..TextStyle::plain(31., 0x0c3424ff) };
    let tw = measure(&mut font, "PROPS", &st);
    c.text(&mut font, "PROPS", 126. - tw / 2., y + 27. - st.size * 0.52, &st);

    c.round_box(264., y, 236., 48., 10., 0x123828ff, 0x4ef6a8ff, 3.5);
    c.round_box(270., y + 6., 224., 36., 6., 0x0d261cff, 0, 0.);
    let sti = TextStyle { bold: 1.5, shear: 0.09, ..TextStyle::plain(28., 0xb8ffe0ff) };
    let twi = measure(&mut font, "PROPS", &sti);
    c.text(&mut font, "PROPS", 382. - twi / 2., y + 24. - sti.size * 0.52, &sti);

    let pixels = c.tiles().remove(0).0;
    melee_engine::gxbridge::register_host_range(pixels.as_ptr(), pixels.len());
    pixels
}

fn paint_tag(name: &str, worn: bool, special: bool, page: Option<(usize, usize)>) -> Box<[u8]> {
    let mut c = Canvas::new(512., 128., 1.);
    let mut font = Font::new();
    let accent = if special { 0x5ad8ffff } else { 0xffc44cff };
    let edge = if special { 0x1a3f6eff } else { 0x7e361aff };
    let dark = if special { 0x142544ff } else { 0x481c17ff };
    c.round_box(14., 14., 490., 108., 14., 0x250f1ba0, 0, 0.);
    let fill = match (special, worn) {
        (false, true) => 0xfff5d4ff,
        (false, false) => 0xffebbbff,
        (true, true) => 0xeafaffff,
        (true, false) => 0xd7f1ffff,
    };
    c.round_box(6., 6., 490., 108., 14., fill, edge, 4.);
    c.round_box(16., 16., 470., 88., 8., 0, if special { 0x86c5e6ff } else { 0xd6a969ff }, 2.);
    if worn {
        c.disc(46., 60., 18., dark, accent, 4.);
        star(&mut c, 46., 60., 13., accent);
    } else {
        c.disc(46., 60., 15., dark, accent, 4.);
        c.disc(43., 56., 4.5, 0xffffffd8, 0, 0.);
    }
    let right_pad = if page.is_some() { 96. } else { 26. };
    let avail = 490. - 78. - right_pad;
    let mut style = TextStyle::plain(44., if special { 0x102342ff } else { 0x411e1aff });
    style.bold = 1.2;
    style.size *= (avail / measure(&mut font, name, &style)).min(1.);
    let w = measure(&mut font, name, &style);
    c.text(&mut font, name, 78. + (avail - w) / 2., 60. - style.size * 0.52, &style);
    if let Some((p, n)) = page {
        let stamp = format!("{p}/{n}");
        c.round_box(406., 32., 70., 56., 10., dark, accent, 3.);
        let s = TextStyle { bold: 1.4, ..TextStyle::plain(30., 0xfff4d2ff) };
        let sw = measure(&mut font, &stamp, &s);
        c.text(&mut font, &stamp, 441. - sw / 2., 60. - s.size * 0.52, &s);
    }
    let pixels = c.tiles().remove(0).0;
    melee_engine::gxbridge::register_host_range(pixels.as_ptr(), pixels.len());
    pixels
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
    for (i, title) in OUTFIT_TABS.into_iter().enumerate() {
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

    for (i, cap) in ["L", "R"].into_iter().enumerate() {
        let xc = 660. + 102. * i as f32;
        c.round_box(xc, 462., 92., 64., 16., 0xd4dae8ff, 0x282c3eff, 4.5);
        c.round_box(xc + 7., 468., 78., 23., 9., 0xf6f8ffff, 0, 0.);
        let st = TextStyle { bold: 2.2, ..TextStyle::plain(38., 0x232638ff) };
        let cw = measure(&mut font, cap, &st);
        c.text(&mut font, cap, xc + 46. - cw / 2., 494. - st.size * 0.52, &st);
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

    let pixels = c.tiles().remove(0).0;
    melee_engine::gxbridge::register_host_range(pixels.as_ptr(), pixels.len());
    pixels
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

    let (l, r) = (-2.3, 10.9);
    let brass = [2., 735., 638., 777.];
    let side = [2., 629., 638., 723.];
    let shadow = [2., 783., 238., 1017.];
    let chassis = [662., 302., 1012., 444.];
    let floor = |x, y, z, w: f32, d: f32, uv| quad([[x - w, y, z - d], [x + w, y, z - d], [x + w, y, z + d], [x - w, y, z + d]], uv);
    floor(HOME, -1.135, 2., 6.7, 6.5, shadow);
    floor(4.3, -1.13, 0., 12., 11.4, shadow);
    floor(-16.0, -1.13, 1.0, 6.8, 5.4, shadow);

    // 3D Diegetic FX Workshop Electronics Workbench on the left end of the bedroom table.
    let wp = [-16.2, 0.0, 1.2];
    let wa = 0.28f32;
    let wq = |pts: [[f32; 3]; 4], uv: [f32; 4]| quad(pts.map(|p| rot_y(p, wp, wa)), uv);
    let (wl, wr, wy0, wy1, wz_back, wz_top, wz_bot) = (-20.8, -11.6, -1.12, 9.5, -2.6, 1.6, 3.3);
    wq([[wl, wy1, wz_back], [wr, wy1, wz_back], [wr, wy1, wz_top], [wl, wy1, wz_top]], chassis);
    wq([[wl, wy1, wz_top], [wr, wy1, wz_top], [wr, wy1 - 0.34, wz_top + 0.06], [wl, wy1 - 0.34, wz_top + 0.06]], brass);
    wq([[wl, wy1, wz_back], [wl, wy1, wz_top], [wl, wy0, wz_bot], [wl, wy0, wz_back]], chassis);
    wq([[wr, wy1, wz_top], [wr, wy1, wz_back], [wr, wy0, wz_back], [wr, wy0, wz_bot]], chassis);
    wq([[wl, wy1, wz_back], [wr, wy1, wz_back], [wr, wy0, wz_back], [wl, wy0, wz_back]], chassis);

    // Toy Box lid & trays on the right side of the table.
    quad([[l, 12.5, -9.], [r, 12.5, -9.], [r, 4., -6.6], [l, 4., -6.6]], [1., 1., 639., 319.]);
    quad([[l, 12.5, -9.5], [r, 12.5, -9.5], [r, 12.5, -9.], [l, 12.5, -9.]], brass);
    for x in [l, r] {
        quad([[x, 12.5, -9.5], [x, 12.5, -9.], [x, 4., -6.6], [x, 4., -7.1]], side);
    }

    let lid_z = |y: f32| -9.02 - (y - 12.5) * 0.28;
    let tab_quad = |x0: f32, x1: f32, y0: f32, y1: f32, z_bias: f32, uv: [f32; 4], tw: f32, th: f32| {
        let (z0, z1) = (lid_z(y0) + z_bias, lid_z(y1) + z_bias);
        quad_wh([[x0, y1, z1], [x1, y1, z1], [x1, y0, z0], [x0, y0, z0]], uv, tw, th);
    };
    tab_quad(-2.28, -1.56, 12.46, 13.16, 0., [660., 462., 752., 526.], 1024., 1024.);
    tab_quad(10.06, 10.78, 12.46, 13.16, 0., [762., 462., 854., 526.], 1024., 1024.);
    // Five spacious Outfit tabs ONLY across the Toy Box lid (HEAD, BACK, BODY, LEGS, SHOES).
    for i in 0..5 {
        let x0 = -1.46 + i as f32 * 2.30;
        let x1 = x0 + 2.16;
        let empty = s.compartments[i].is_empty();
        if empty {
            gx::GXSetTevColor(GX_TEVREG0 as _, GXColor { r: 120, g: 115, b: 130, a: 170 });
        }
        let active = i == s.slot;
        let y1 = if active { 13.48 + 0.10 * s.tray_pop } else { 13.20 };
        let y_uv = 6. + 56. * i as f32;
        let uv = if active { [660., y_uv, 832., y_uv + 54.] } else { [842., y_uv, 1014., y_uv + 46.] };
        tab_quad(x0, x1, 12.44, y1, if active { 0.03 } else { 0. }, uv, 1024., 1024.);
        if empty {
            gx::GXSetTevColor(GX_TEVREG0 as _, GXColor { r: 255, g: 255, b: 255, a: 255 });
        }
        if s.worn[i].is_some() {
            tab_quad(x1 - 0.34, x1 + 0.04, y1 - 0.32, y1 + 0.04, 0.07, [874., 468., 926., 520.], 1024., 1024.);
        }
    }

    // Four character-specific Special Move tabs mounted cleanly along the top crown of the FX Workbench!
    if !s.move_tabs.is_empty() {
        let mut mtex: GXTexObj = std::mem::zeroed();
        gx::GXInitTexObj(&mut mtex, s.move_tabs.as_ptr().cast_mut(), 512, 512, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
        gx::GXLoadTexObj(&mut mtex, 0);
        for m in 0..4 {
            let slot = SLOT_MOVES + m;
            let active = slot == s.slot || (s.bench.editing && s.bench.slot == m);
            let mx0 = wl + 0.25 + m as f32 * 2.20;
            let mx1 = mx0 + 2.08;
            let my0 = wy1 - 0.02;
            let my1 = wy1 + if active { 0.96 + 0.10 * s.tray_pop } else { 0.76 };
            let mz = wz_top - 0.05;
            let y_uv = 6. + 60. * m as f32;
            let uv = if active { [8., y_uv, 244., y_uv + 54.] } else { [264., y_uv, 500., y_uv + 48.] };
            quad_wh(
                [[mx0, my1, mz], [mx1, my1, mz], [mx1, my0, mz], [mx0, my0, mz]].map(|p| rot_y(p, wp, wa)),
                uv,
                512.,
                512.,
            );
        }
        gx::GXLoadTexObj(&mut tex, 0);
        for m in 0..4 {
            let slot = SLOT_MOVES + m;
            if s.worn[slot].is_some() {
                let active = slot == s.slot || (s.bench.editing && s.bench.slot == m);
                let mx1 = wl + 0.25 + m as f32 * 2.20 + 2.08;
                let my1 = wy1 + if active { 0.96 + 0.10 * s.tray_pop } else { 0.76 };
                let mz = wz_top + 0.02;
                quad_wh(
                    [[mx1 - 0.30, my1 + 0.04, mz], [mx1 + 0.04, my1 + 0.04, mz], [mx1 + 0.04, my1 - 0.30, mz], [mx1 - 0.30, my1 - 0.30, mz]]
                        .map(|p| rot_y(p, wp, wa)),
                    [938., 468., 990., 520.],
                    1024.,
                    1024.,
                );
            }
        }
    }

    // Fantastical Wooden Prop Cupboard station on the far-right of the bedroom table.
    let active_shelf = (s.slot >= SLOT_PROPS).then(|| s.slot - SLOT_PROPS);
    let active_cell = (s.slot >= SLOT_PROPS && !s.prop_editor.active).then(|| s.cursors[s.slot] % 9);
    cupboard::draw(&s.cupboard_tex, active_shelf, active_cell, s.pulse, s.tray_pop);
    gx::GXLoadTexObj(&mut tex, 0);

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
    let cursor = s.cursors[s.slot];
    if s.slot < SLOT_PROPS {
        for idx in s.tray_span.clone() {
            let [x, y, z] = SPOTS[idx % 9];
            floor(x, y - 0.43, z, 2.1, 2.1, shadow);
            if cursor == idx {
                let rr = 2.28 + 0.08 * s.pulse.sin();
                floor(x, y + 0.05, z, rr, rr, [490., 819., 650., 979.]);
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

    // Sloped CRT & Rotary-Knob Faceplate on the 3D FX Workbench.
    if !s.crt_tex.is_empty() {
        let mut ctex: GXTexObj = std::mem::zeroed();
        gx::GXInitTexObj(&mut ctex, s.crt_tex.as_ptr().cast_mut(), 512, 512, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
        gx::GXLoadTexObj(&mut ctex, 0);
        let face = [
            [wl + 0.16, wy1 - 0.32, wz_top + 0.08],
            [wr - 0.16, wy1 - 0.32, wz_top + 0.08],
            [wr - 0.16, wy0 + 0.18, wz_bot + 0.04],
            [wl + 0.16, wy0 + 0.18, wz_bot + 0.04],
        ]
        .map(|p| rot_y(p, wp, wa));
        quad_wh(face, [2., 2., 510., 510.], 512., 512.);
    }

    // Front paper tag on the Toy Box.
    if !s.tag.is_empty() {
        let mut tag_tex: GXTexObj = std::mem::zeroed();
        gx::GXInitTexObj(&mut tag_tex, s.tag.as_ptr().cast_mut(), 512, 128, GX_TF_RGBA8 as _, GX_CLAMP as _, GX_CLAMP as _, 0);
        gx::GXLoadTexObj(&mut tag_tex, 0);
        quad_wh([[0.85, 0.72, 6.65], [7.75, 0.94, 6.65], [7.75, -0.52, 7.65], [0.85, -0.74, 7.65]], [2., 2., 506., 124.], 512., 128.);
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
    if s.slot >= SLOT_MOVES && s.slot < SLOT_PROPS {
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
                let len = if cursor == idx { 2.35 + 0.22 * s.pulse.sin() } else { 2.05 };
                draw_laser_mini(add(p0, scale3(dir, 0.08)), add(p0, scale3(dir, len)), 0.40, 0.58, pal, s.pulse + idx as f32);
            }
        } else if m_slot == 2 && is_native_spacie(s.ck, m_slot) {
            for idx in s.tray_span.clone() {
                if Some(idx) == worn {
                    continue;
                }
                let Kind::Move { pal, .. } = s.compartments[s.slot][idx].kind else { continue };
                let (pos, size, _, _) = item_arc(s, idx);
                let boost = if cursor == idx { 1.08 + 0.05 * s.pulse.sin() } else { 1.0 };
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
                let (pos, size, _, _) = item_arc(s, idx);
                let rad = 1.55 * size * if cursor == idx { 1.12 + 0.05 * s.pulse.sin() } else { 1.0 };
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
                let (pos, size, _, _) = item_arc(s, idx);
                let rad = 1.32 * size * if cursor == idx { 1.08 + 0.05 * s.pulse.sin() } else { 1.0 };
                let spin = if cursor == idx { (s.pulse * 0.6).sin() * 0.85 } else { (idx as f32 * 0.7 - 0.5).sin() * 0.45 };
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
