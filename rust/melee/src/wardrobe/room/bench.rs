use super::*;
use melee_gx::GxColor;

// External CharacterKind 0..26 -> wardrobe TABLE / nucleus FIGHTERS index.
pub(super) const CK_TO_FK: [usize; 26] = [
    2, 3, 1, 24, 4, 5, 6, 17, 0, 18, 16, 8, 9, 12, 10, 15, 13, 14, 19, 7, 22, 20, 21, 26, 23, 25,
];

pub(super) const CAST_NAMES: [&str; 26] = [
    "C. Falcon", "Donkey Kong", "Fox", "Mr. G&W", "Kirby", "Bowser", "Link", "Luigi", "Mario",
    "Marth", "Mewtwo", "Ness", "Peach", "Pikachu", "Ice Climbers", "Jigglypuff", "Samus",
    "Yoshi", "Zelda", "Sheik", "Falco", "Young Link", "Dr. Mario", "Roy", "Pichu", "Ganondorf",
];

// Character-specific short lid-tab labels for Neutral-B, Side-B, Up-B, Down-B.
pub(super) const CAST_TABS: [[&str; 4]; 26] = [
    ["PUNCH", "BOOST", "DIVE", "KICK"],
    ["PUNCH", "HEADBT", "SPIN", "SLAP"],
    ["LASER", "ILLUSN", "FIRE", "SHINE"],
    ["CHEF", "JUDGE", "FIRE", "BUCKET"],
    ["INHALE", "HAMMER", "CUTTER", "STONE"],
    ["BREATH", "CLAW", "WHIRL", "BOMB"],
    ["BOW", "BOOMRG", "SPIN", "BOMB"],
    ["FIREBL", "MISSL", "SUPER", "CYCLON"],
    ["FIREBL", "CAPE", "SUPER", "TORNDO"],
    ["BREAKR", "DANCE", "SLASH", "COUNTR"],
    ["SHADOW", "CONFUS", "TELEPT", "DISABL"],
    ["FLASH", "PKFIRE", "THUNDR", "MAGNET"],
    ["TOAD", "BOMBER", "PARASL", "TURNIP"],
    ["TJOLT", "SKULL", "QUICK", "THUNDR"],
    ["ICESHT", "SQUALL", "BELAY", "BLZZRD"],
    ["ROLL", "POUND", "SING", "REST"],
    ["CHARGE", "MISSL", "SCREW", "BOMB"],
    ["EGGLAY", "ROLL", "EGG", "BOMB"],
    ["NAYRU", "DINS", "FARORE", "TRNSFM"],
    ["NEEDLE", "CHAIN", "VANISH", "TRNSFM"],
    ["LASER", "PHNTSM", "FIRE", "SHINE"],
    ["BOW", "BOOMRG", "SPIN", "BOMB"],
    ["PILL", "SHEET", "SUPER", "TORNDO"],
    ["FLARE", "DBLED", "BLAZER", "COUNTR"],
    ["TJOLT", "SKULL", "QUICK", "THUNDR"],
    ["PUNCH", "GERUDO", "DARKDV", "WIZFOT"],
];

pub(super) const CAST_MOVES: [[&str; 4]; 26] = [
    ["Falcon Punch", "Raptor Boost", "Falcon Dive", "Falcon Kick"],
    ["Giant Punch", "Headbutt", "Spinning Kong", "Hand Slap"],
    ["Blaster", "Fox Illusion", "Fire Fox", "Reflector"],
    ["Chef", "Judge", "Fire", "Oil Panic"],
    ["Inhale", "Hammer", "Final Cutter", "Stone"],
    ["Fire Breath", "Koopa Claw", "Whirling Fortress", "Bowser Bomb"],
    ["Hero's Bow", "Boomerang", "Spin Attack", "Bomb"],
    ["Fireball", "Green Missile", "Super Jump Punch", "Luigi Cyclone"],
    ["Fireball", "Super Cape", "Super Jump Punch", "Mario Tornado"],
    ["Shield Breaker", "Dancing Blade", "Dolphin Slash", "Counter"],
    ["Shadow Ball", "Confusion", "Teleport", "Disable"],
    ["PK Flash", "PK Fire", "PK Thunder", "PSI Magnet"],
    ["Toad", "Peach Bomber", "Parasol", "Vegetable"],
    ["Thunder Jolt", "Skull Bash", "Quick Attack", "Thunder"],
    ["Ice Shot", "Squall Hammer", "Belay", "Blizzard"],
    ["Rollout", "Pound", "Sing", "Rest"],
    ["Charge Shot", "Missile", "Screw Attack", "Bomb"],
    ["Egg Lay", "Egg Roll", "Egg Throw", "Yoshi Bomb"],
    ["Nayru's Love", "Din's Fire", "Farore's Wind", "Transform"],
    ["Needle Storm", "Chain", "Vanish", "Transform"],
    ["Blaster", "Falco Phantasm", "Fire Bird", "Reflector"],
    ["Fire Bow", "Boomerang", "Spin Attack", "Bomb"],
    ["Megavitamin", "Super Sheet", "Super Jump Punch", "Dr. Tornado"],
    ["Flare Blade", "Double-Edge", "Blazer", "Counter"],
    ["Thunder Jolt", "Skull Bash", "Quick Attack", "Thunder"],
    ["Warlock Punch", "Gerudo Dragon", "Dark Dive", "Wizard's Foot"],
];

// Exact Pl??AJ action IDs for Neutral-B, Side-B, Up-B, Down-B across all 26 retail CharacterKinds.
pub(super) const SPECIAL_ACTIONS: [[u32; 4]; 26] = [
    [301, 303, 307, 311],
    [319, 329, 331, 333],
    [295, 301, 307, 313],
    [295, 297, 315, 317],
    [305, 322, 324, 332],
    [295, 301, 311, 313],
    [296, 302, 308, 310],
    [295, 297, 308, 310],
    [295, 297, 299, 301],
    [295, 303, 321, 323],
    [295, 305, 307, 312],
    [299, 307, 309, 318],
    [301, 302, 308, 312],
    [295, 297, 306, 312],
    [295, 297, 301, 311],
    [300, 317, 319, 323],
    [297, 303, 307, 295],
    [295, 301, 309, 311],
    [295, 297, 303, 307],
    [295, 303, 309, 313],
    [295, 301, 307, 313],
    [296, 302, 308, 310],
    [295, 297, 299, 301],
    [295, 303, 321, 323],
    [295, 297, 306, 312],
    [301, 303, 307, 311],
];

// [style 0..6 (spacie moves 0..3), outer 0..12, core 0..12, width 0..9, glow 0..9, trail 0..9, speed 0..9]
pub(super) type Tune = [u8; 7];
const DEFAULT_TUNE: Tune = [0, 3, 1, 4, 5, 4, 4];
const MAXIMA: [u8; 7] = [5, 11, 11, 8, 8, 8, 8];

const OUTER_SWATCHES: [[u8; 3]; 12] = [
    rgb(0xd98a18), // Royal Gold
    rgb(0x146b48), // Plague Emerald
    rgb(0x234cd4), // Starlight Cobalt
    rgb(0xe81c88), // Overclock Magenta
    rgb(0x0e58b8), // Tidewake Ocean
    rgb(0x741ea8), // Hollow Violet
    rgb(0x8e0e28), // Regalia Crimson
    rgb(0xf02c58), // Heatwave Coral
    rgb(0x7c1eff), // Static Purple
    rgb(0x16b8d8), // Plasma Cyan
    rgb(0x38b820), // Bio Lime
    rgb(0xd84012), // Solar Flame
];

const CORE_SWATCHES: [[u8; 3]; 12] = [
    rgb(0xfff6d8), // Ivory White
    rgb(0x2cf4ff), // Electric Cyan
    rgb(0xffd248), // Crown Gold
    rgb(0x44f2a2), // Spectral Mint
    rgb(0xff38c4), // Neon Pink
    rgb(0xff841e), // Ember Orange
    rgb(0xff3254), // Ruby Flash
    rgb(0xfff884), // Strobe Lemon
    rgb(0x6ce6ff), // Sky Ice
    rgb(0xd8a8ff), // Astral Lilac
    rgb(0x8cff44), // Acid Lime
    rgb(0xffffff), // Pure White
];

pub(super) fn is_native_spacie(ck: usize, move_slot: usize) -> bool {
    matches!(ck, 2 | 20) && move_slot != 1
}

pub(super) fn shape_names(ck: usize, move_slot: usize) -> &'static [&'static str] {
    match (is_native_spacie(ck, move_slot), move_slot) {
        (true, 0) => &["Plasma", "Comet", "Arc", "Plasma+"],
        (true, 2) => &["Wings", "Flame", "Plume", "Flame+"],
        (true, 3) => &["Prism", "Halo", "Diamond", "Lattice", "Prism+"],
        _ => &["Vortex", "Glyph", "Blaze", "Bolt", "Frost", "Orbit", "Vortex+"],
    }
}

pub(super) fn card_family(ck: usize, move_slot: usize) -> melee_gx::own_fx::Drawing {
    use melee_gx::own_fx::Drawing;
    match (is_native_spacie(ck, move_slot), move_slot) {
        (true, 0) => Drawing::Laser,
        (true, 2) => Drawing::FireBird,
        (true, 3) => Drawing::Shine,
        _ => Drawing::Aura,
    }
}

/// The badge of a card style: what its program costs, or why the move's first style shows.
fn card_budget(ck: usize, move_slot: usize, style: u8) -> Option<String> {
    use melee_gx::own_fx::cards;
    let family = card_family(ck, move_slot);
    cards::is_card(family, style).then(|| match cards::program(family, style) {
        Some(p) => format!("FX v1     {} / {} OPS     {} / {} COST", p.len, cards::MAX_OPS, p.cost, cards::MAX_COST),
        None => "Invalid .fx file   •   Using the first style".into(),
    })
}

pub(super) fn tune_palette(t: Tune) -> Palette {
    let c0 = OUTER_SWATCHES[t[1].min(11) as usize];
    let c2 = CORE_SWATCHES[t[2].min(11) as usize];
    let c1 = std::array::from_fn(|i| ((c0[i] as u16 * 2 + c2[i] as u16 * 3) / 5).min(255) as u8);
    [c0, c1, c2]
}

pub(super) fn tune_gx(t: Tune) -> [GxColor; 3] {
    let pal = tune_palette(t);
    let alphas = [t[0].min(6) * 16 + t[3].min(8), t[6].min(8) * 16 + t[4].min(8), t[5].min(8)];
    std::array::from_fn(|i| GxColor::new(pal[i][0], pal[i][1], pal[i][2], alphas[i]))
}

pub(super) fn encode_tune(t: Tune) -> String {
    t.iter().map(|&v| char::from_digit(v as u32, 16).unwrap_or('0')).collect()
}

pub(super) fn decode_tune(s: &str) -> Option<Tune> {
    if s.len() != 7 {
        return None;
    }
    let mut out = [0u8; 7];
    for (i, ch) in s.chars().enumerate() {
        let v = ch.to_digit(16)? as u8;
        if v > MAXIMA[i] {
            return None;
        }
        out[i] = v;
    }
    Some(out)
}

#[derive(Clone)]
pub(super) struct Bench {
    pub editing: bool,
    pub table_menu: usize,
    pub mix_menu: bool,
    pub mix_cursor: usize,
    pub mix_labels: [String; 3],
    pub slot: usize,
    pub field: usize,
    pub live: Tune,
    pub status: Option<(u8, String)>,
    pub customs: Vec<Vec<(String, Tune)>>, // indexed by ck * 4 + move_slot
}

impl Default for Bench {
    fn default() -> Self {
        Self {
            editing: false,
            table_menu: 0,
            mix_menu: false,
            mix_cursor: 0,
            mix_labels: ["Mix 1".into(), "Mix 2".into(), "Mix 3".into()],
            slot: 0,
            field: 0,
            live: DEFAULT_TUNE,
            status: None,
            customs: vec![Vec::new(); 26 * 4],
        }
    }
}

impl Bench {
    pub fn customs_for(&self, ck: usize, move_slot: usize) -> &[(String, Tune)] {
        &self.customs[ck * 4 + move_slot]
    }

    pub fn add_or_update_custom(&mut self, ck: usize, move_slot: usize, tune: Tune) -> (usize, String) {
        let shapes = shape_names(ck, move_slot);
        let shape = shapes[(tune[0] as usize).min(shapes.len() - 1)];
        let list = &mut self.customs[ck * 4 + move_slot];
        if let Some(pos) = list.iter().position(|(_, t)| *t == tune) {
            return (pos, list[pos].0.clone());
        }
        let n = list.len() + 1;
        let name = format!("Custom {shape} {n}");
        list.push((name.clone(), tune));
        (list.len() - 1, name)
    }

    pub fn sync_from_slot(&mut self, ck: usize, slot: usize, item: Option<&Item>) {
        self.slot = slot;
        if let Some(it) = item {
            if let Kind::Move { tune: Some(t), .. } = it.kind {
                self.live = t;
                return;
            }
        }
        let line_hint = (ck + slot * 3) % 9;
        self.live = [0, line_hint as u8, ((line_hint + 1) % 9) as u8, 4, 5, 4, 4];
    }

    pub fn paint_crt(&self, ck: usize, worn_move: Option<&str>, editor: Option<&super::editor::Editor>) -> Box<[u8]> {
        let mut c = Canvas::new(512., 512., 1.);
        let mut font = Font::new();
        let gold = 0xffc84eff;
        let cyan = 0x66f4f0ff;
        let green = 0x4ef6a8ff;
        let cream = 0xf4f0dcff;

        // Heavy retro instrument bezel & brushed slate lower deck.
        c.round_box(2., 2., 508., 508., 22., 0x1c2233ff, 0xd49a42ff, 6.);
        c.round_box(12., 12., 488., 488., 16., 0x262e42ff, 0x4a5878ff, 3.);
        for (sx, sy) in [(24., 24.), (488., 24.), (24., 488.), (488., 488.)] {
            c.disc(sx, sy, 6.5, 0x8d99b0ff, 0x141824ff, 2.);
        }

        if let Some(editor) = editor {
            let style = shape_names(ck, self.slot)[self.live[0] as usize];
            editor.paint(&mut c, &mut font, &format!("{style} / Modifier Stack"));
            return crt_texture(c);
        }

        // Upper recessed phosphor CRT monitor (y = 20..186).
        c.round_box(24., 20., 464., 166., 18., 0x0b1018ff, 0x111824ff, 5.);
        c.vgrad(32., 28., 448., 150., 0x071b22ff, 0x0e333cff);
        for gy in (40..174).step_by(22) {
            c.rect(36., gy as f32, 440., 1., 0x38b8a824);
        }
        for gx in (56..464).step_by(36) {
            c.rect(gx as f32, 32., 1., 142., 0x38b8a820);
        }

        let draw_txt = |c: &mut Canvas, font: &mut Font, text: &str, x: f32, y: f32, max_w: f32, size: f32, col: u32, bold: f32| {
            let mut st = TextStyle { bold, ..TextStyle::plain(size, col) };
            st.size *= (max_w / measure(font, text, &st)).min(1.);
            c.text(font, text, x, y, &st);
        };

        let header = format!("{}  •  {}", CAST_NAMES[ck], CAST_MOVES[ck][self.slot]);
        draw_txt(&mut c, &mut font, &header, 46., 36., 420., 31., gold, 1.5);

        let budget;
        let badge = if let Some((_, msg)) = &self.status {
            msg.as_str()
        } else if !self.editing && self.mix_menu {
            "SAVED MIXES   •   UP/DOWN + A TO LOAD"
        } else if !self.editing {
            "TABLE MENU   •   UP/DOWN + A TO SELECT"
        } else if let Some(card) = card_budget(ck, self.slot, self.live[0]) {
            budget = card;
            &budget
        } else if let Some(w) = worn_move {
            w
        } else {
            "LIVE SHADER PREVIEW   •   A MINT TO BOX"
        };
        let badge_col = if self.status.is_some() { green } else { cyan };
        draw_txt(&mut c, &mut font, badge, 48., 74., 416., 21., badge_col, 1.1);

        // Live CRT waveform trace visualizing the current Style, Width, Trail, and Speed.
        let t = self.live;
        let pal = tune_palette(t);
        let trace_c = u32::from_be_bytes([pal[1][0], pal[1][1], pal[1][2], 235]);
        let core_c = u32::from_be_bytes([pal[2][0], pal[2][1], pal[2][2], 255]);
        let amp = 8. + t[5] as f32 * 2.4;
        let freq = 0.045 + t[6] as f32 * 0.012;
        let thick = 2.5 + t[3] as f32 * 0.55;
        for step in 0..84 {
            let px = 48. + step as f32 * 4.95;
            let u = step as f32 / 84.;
            let wave = match t[0] {
                2 | 3 => ((step * 7 % 13) as f32 - 6.) * 0.22 * amp * (3.14 * u).sin(),
                1 => (px * freq).sin() * amp * (1. - u) * 0.85,
                _ => (px * freq).sin() * amp * 0.55,
            };
            let py = 136. + wave;
            c.disc(px, py, thick + 1.8, trace_c & 0xffffff66, 0, 0.);
            c.disc(px, py, thick * 0.65, core_c, 0, 0.);
        }

        // Signal modifier pills when a card preset is selected.
        if let Some(pills) = melee_gx::own_fx::cards::program(card_family(ck, self.slot), self.live[0]).map(|p| p.signals) {
            let mut px = 42.;
            for sig in pills.into_iter().take(7) {
                let label = sig.to_ascii_uppercase();
                let st = TextStyle { bold: 1.1, ..TextStyle::plain(13., 0x0b1a20ff) };
                let pw = (measure(&mut font, &label, &st) + 14.).max(38.);
                if px + pw > 472. {
                    break;
                }
                c.round_box(px, 152., pw, 20., 6., cyan, 0x0d2b36ff, 1.5);
                c.text(&mut font, &label, px + 7., 155., &st);
                px += pw + 6.;
            }
        }

        // Lower deck: Saved Mixes list, Table Menu, or rotary knobs when editing.
        if !self.editing && self.mix_menu {
            for (i, label) in self.mix_labels.iter().enumerate() {
                let y = 218. + 64. * i as f32;
                let active = self.mix_cursor == i;
                c.round_box(
                    26., y - 2., 460., 48., 10.,
                    if active { 0x1d4363ff } else { 0x151c2bff },
                    if active { cyan } else { 0x3b4863ff },
                    if active { 2.5 } else { 1.5 },
                );
                let marker = if active { ">" } else { " " };
                draw_txt(&mut c, &mut font, marker, 42., y + 8., 20., 26., gold, 1.4);
                draw_txt(&mut c, &mut font, label, 68., y + 8., 396., 24., if active { gold } else { cream }, 1.2);
            }
        } else if !self.editing {
            let items: [&str; 8] = [
                "Open Toy Box",
                "FX Workshop",
                "Fight (VS CPU)",
                "Save Mix",
                "Saved Mixes",
                "Switch Fighter",
                "Preview Move",
                "Reload .fx",
            ];
            for (i, label) in items.into_iter().enumerate() {
                let y = 194. + 32. * i as f32;
                let active = self.table_menu == i;
                c.round_box(
                    26., y - 2., 460., 29., 7.,
                    if active { 0x1d4363ff } else { 0x151c2bff },
                    if active { cyan } else { 0x3b4863ff },
                    if active { 2.5 } else { 1.5 },
                );
                let marker = if active { ">" } else { " " };
                draw_txt(&mut c, &mut font, marker, 40., y + 1., 20., 22., gold, 1.4);
                draw_txt(&mut c, &mut font, label, 66., y + 1., 400., 22., if active { gold } else { cream }, 1.2);
            }
        } else {
        let shapes = shape_names(ck, self.slot);
        let rows = ["Style", "Outer", "Core", "Width", "Glow", "Trail", "Speed"];
        for (i, title) in rows.into_iter().enumerate() {
            let y = 196. + 37. * i as f32;
            let active = self.editing && self.field == i;
            if active {
                c.round_box(26., y - 2., 460., 34., 8., 0x1d4363ff, cyan, 2.5);
            }
            // Physical rotary knob dial on each row.
            let kx = 46.;
            let ky = y + 15.;
            let norm_v = t[i] as f32 / MAXIMA[i].max(1) as f32;
            let ang = -2.35 + norm_v * 4.70;
            c.disc(kx, ky, 12., 0x151a26ff, if active { gold } else { 0x6f7e99ff }, 2.5);
            c.disc(kx + ang.sin() * 6.5, ky - ang.cos() * 6.5, 2.8, if active { gold } else { cyan }, 0, 0.);

            draw_txt(&mut c, &mut font, title, 70., y + 2., 125., 24., if active { gold } else { cream }, 1.2);

            match i {
                0 => {
                    // three chips show, the page that holds the chosen shape
                    let page = (t[0] as usize).min(shapes.len() - 1) / 3;
                    for (si, &sname) in shapes.iter().skip(page * 3).take(3).enumerate() {
                        let bx = 198. + si as f32 * 94.;
                        let on = t[0] as usize == page * 3 + si;
                        c.round_box(bx, y + 2., 88., 26., 7., if on { 0x13384eff } else { 0x151c2bff }, if on { gold } else { 0x3b4863ff }, 2.);
                        let st = TextStyle { bold: 1.3, ..TextStyle::plain(20., if on { gold } else { 0x9fb0ccff }) };
                        let tw = measure(&mut font, sname, &st);
                        c.text(&mut font, sname, bx + 44. - tw / 2., y + 15. - st.size * 0.52, &st);
                    }
                }
                1 | 2 => {
                    let bank = if i == 1 { &OUTER_SWATCHES } else { &CORE_SWATCHES };
                    let sel = t[i] as usize;
                    for (ci, &[r, g, b]) in bank.iter().enumerate() {
                        let sx = 198. + ci as f32 * 23.5;
                        let on = ci == sel;
                        c.round_box(
                            sx - if on { 1.5 } else { 0. },
                            y + if on { 1. } else { 4. },
                            if on { 22. } else { 19. },
                            if on { 27. } else { 21. },
                            4.,
                            u32::from_be_bytes([r, g, b, 255]),
                            if on { 0xffffffff } else { 0x111622ff },
                            if on { 2.5 } else { 1. },
                        );
                    }
                }
                _ => {
                    for seg in 0..9 {
                        let bx = 198. + seg as f32 * 31.;
                        let lit = seg <= t[i];
                        let seg_c = if !lit {
                            0x192336ff
                        } else if seg >= 7 {
                            gold
                        } else {
                            cyan
                        };
                        c.round_box(bx, y + 4., 25., 21., 4., seg_c, 0x0d1320ff, 1.);
                    }
                }
            }
        }
        }

        c.round_box(24., 460., 464., 32., 8., 0x121826ff, 0x3b4a68ff, 1.5);
        draw_txt(
            &mut c,
            &mut font,
            if self.editing {
                "Z+A Cards   A Mint   L/R Move   X/Y Fighter   B Table   Start Save"
            } else if self.mix_menu {
                "Up/Down Mix   A Load   B Back to Table Menu"
            } else {
                "Up/Down Select   A Confirm   L/R Tab   B Preview   Start Save"
            },
            36.,
            466.,
            440.,
            19.,
            cream,
            1.1,
        );

        crt_texture(c)
    }
}

fn crt_texture(c: Canvas) -> Box<[u8]> {
    let pixels = c.tiles().remove(0).0;
    melee_engine::gxbridge::register_host_range(pixels.as_ptr(), pixels.len());
    pixels
}
