//! Per-fighter profile: names, Toy Box move tables and rendering exceptions of the 27 retail fighters, in
//! `FighterKind` order. The sockets come from the disc (measure.rs).

use super::glb_import::{lookup_default_socket, lookup_fit_and_default};
use super::model::{Parent, SocketId, SocketProfile};
use std::sync::LazyLock;

pub const FIGHTER_COUNT: usize = 27;
pub const CAST_COUNT: usize = 26;

/// External `CharacterKind` (0..26) -> internal `FighterKind` (0..27).
pub const CK_TO_FK: [usize; CAST_COUNT] = [
    2, 3, 1, 24, 4, 5, 6, 17, 0, 18, 16, 8, 9, 12, 10, 15, 13, 14, 19, 7, 22, 20, 21, 26, 23, 25,
];

/// Complete Toy Box & Prop profile for one retail fighter.
#[derive(Clone, Debug)]
pub struct FighterProfile {
    /// Internal `FighterKind` index (0..27), matching `wardrobe::TABLE.fighters` and `nucleus::catalog::FIGHTERS`.
    pub fk: usize,
    /// External `CharacterKind` index (0..26); `None` for Nana (who shares Popo's `ck = 14`).
    pub ck: Option<usize>,
    /// Two-letter disc file prefix (`"Fc"`, `"Kb"`, `"Gw"`, ...).
    pub pl: &'static str,
    /// Display name for the Toy Box UI.
    pub name: &'static str,
    /// Short Toy Box lid-tab labels for Neutral-B, Side-B, Up-B, Down-B.
    pub move_tabs: [&'static str; 4],
    /// Full special move names for Neutral-B, Side-B, Up-B, Down-B.
    pub move_names: [&'static str; 4],
    /// Exact `Pl??AJ` action IDs for Neutral-B, Side-B, Up-B, Down-B.
    pub special_actions: [u32; 4],
    /// Fox & Falco use native blaster / shine / Fire Bird FX rather than generic auras on N/Up/Down-B.
    pub is_spacie: bool,
    /// Mr. Game & Watch's model is white on the disc and painted black at runtime.
    pub silhouette_ink: bool,
}

impl FighterProfile {
    pub fn socket(&self, id: SocketId) -> Option<&SocketProfile> {
        super::measure::sockets(self.fk)[id as usize].as_ref()
    }

    /// Return the calibrated socket, falling back cleanly to `Waist`/`Head`/`Root` if an optional
    /// socket (like `Tail` or `Weapon`) is unavailable on this fighter.
    pub fn socket_or_fallback(&self, id: SocketId) -> &SocketProfile {
        if let Some(s) = self.socket(id) {
            return s;
        }
        let fallback = match id {
            SocketId::Tail => SocketId::Waist,
            SocketId::Weapon => SocketId::HandR,
            _ => SocketId::Root,
        };
        self.socket(fallback)
            .or_else(|| self.socket(SocketId::Root))
            .expect("every fighter profile has a Root socket")
    }

    /// How many times larger a prop is on this parent than where it goes by itself, at the same scale.
    pub fn fit(&self, prop: &str, parent: Parent) -> [f32; 3] {
        let (Parent::Socket(to), Some(first)) = (parent, lookup_default_socket(prop)) else { return [1.0; 3] };
        let [to, first] = [to, first].map(|s| lookup_fit_and_default(prop).0.scale_for(self.socket_or_fallback(s).dimensions));
        std::array::from_fn(|i| to[i] / first[i].max(1e-4))
    }

    /// How far from its socket another player's prop may be: as far as this fighter's own body goes.
    pub fn reach(&self) -> f32 {
        let all = self.socket_or_fallback(SocketId::Root).dimensions;
        (0.8 * all.into_iter().fold(0.0, f32::max)).max(super::model::ONLINE_MAX_POS)
    }

    /// All sockets available on this fighter in canonical order.
    pub fn available_sockets(&self) -> Vec<SocketId> {
        SocketId::ALL.into_iter().filter(|&s| self.socket(s).is_some()).collect()
    }

    pub fn is_native_spacie_move(&self, move_slot: usize) -> bool {
        self.is_spacie && move_slot != 1
    }
}

pub(super) struct Meta {
    pub pl: &'static str,
    pub name: &'static str,
    tabs: [&'static str; 4],
    moves: [&'static str; 4],
    actions: [u32; 4],
}

// Indexed by FighterKind (0..27).
pub(super) static META: [Meta; FIGHTER_COUNT] = [
    Meta { pl: "Mr", name: "Mario", tabs: ["FIREBL", "CAPE", "SUPER", "TORNDO"], moves: ["Fireball", "Super Cape", "Super Jump Punch", "Mario Tornado"], actions: [295, 297, 299, 301] },
    Meta { pl: "Fx", name: "Fox", tabs: ["LASER", "ILLUSN", "FIRE", "SHINE"], moves: ["Blaster", "Fox Illusion", "Fire Fox", "Reflector"], actions: [295, 301, 307, 313] },
    Meta { pl: "Ca", name: "C. Falcon", tabs: ["PUNCH", "BOOST", "DIVE", "KICK"], moves: ["Falcon Punch", "Raptor Boost", "Falcon Dive", "Falcon Kick"], actions: [301, 303, 307, 311] },
    Meta { pl: "Dk", name: "Donkey Kong", tabs: ["PUNCH", "HEADBT", "SPIN", "SLAP"], moves: ["Giant Punch", "Headbutt", "Spinning Kong", "Hand Slap"], actions: [319, 329, 331, 333] },
    Meta { pl: "Kb", name: "Kirby", tabs: ["INHALE", "HAMMER", "CUTTER", "STONE"], moves: ["Inhale", "Hammer", "Final Cutter", "Stone"], actions: [305, 322, 324, 332] },
    Meta { pl: "Kp", name: "Bowser", tabs: ["BREATH", "CLAW", "WHIRL", "BOMB"], moves: ["Fire Breath", "Koopa Claw", "Whirling Fortress", "Bowser Bomb"], actions: [295, 301, 311, 313] },
    Meta { pl: "Lk", name: "Link", tabs: ["BOW", "BOOMRG", "SPIN", "BOMB"], moves: ["Hero's Bow", "Boomerang", "Spin Attack", "Bomb"], actions: [296, 302, 308, 310] },
    Meta { pl: "Sk", name: "Sheik", tabs: ["NEEDLE", "CHAIN", "VANISH", "TRNSFM"], moves: ["Needle Storm", "Chain", "Vanish", "Transform"], actions: [295, 303, 309, 313] },
    Meta { pl: "Ns", name: "Ness", tabs: ["FLASH", "PKFIRE", "THUNDR", "MAGNET"], moves: ["PK Flash", "PK Fire", "PK Thunder", "PSI Magnet"], actions: [299, 307, 309, 318] },
    Meta { pl: "Pe", name: "Peach", tabs: ["TOAD", "BOMBER", "PARASL", "TURNIP"], moves: ["Toad", "Peach Bomber", "Parasol", "Vegetable"], actions: [301, 302, 308, 312] },
    Meta { pl: "Pp", name: "Ice Climbers", tabs: ["ICESHT", "SQUALL", "BELAY", "BLZZRD"], moves: ["Ice Shot", "Squall Hammer", "Belay", "Blizzard"], actions: [295, 297, 301, 311] },
    Meta { pl: "Nn", name: "Nana", tabs: ["ICESHT", "SQUALL", "BELAY", "BLZZRD"], moves: ["Ice Shot", "Squall Hammer", "Belay", "Blizzard"], actions: [295, 297, 301, 311] },
    Meta { pl: "Pk", name: "Pikachu", tabs: ["TJOLT", "SKULL", "QUICK", "THUNDR"], moves: ["Thunder Jolt", "Skull Bash", "Quick Attack", "Thunder"], actions: [295, 297, 306, 312] },
    Meta { pl: "Ss", name: "Samus", tabs: ["CHARGE", "MISSL", "SCREW", "BOMB"], moves: ["Charge Shot", "Missile", "Screw Attack", "Bomb"], actions: [297, 303, 307, 295] },
    Meta { pl: "Ys", name: "Yoshi", tabs: ["EGGLAY", "ROLL", "EGG", "BOMB"], moves: ["Egg Lay", "Egg Roll", "Egg Throw", "Yoshi Bomb"], actions: [295, 301, 309, 311] },
    Meta { pl: "Pr", name: "Jigglypuff", tabs: ["ROLL", "POUND", "SING", "REST"], moves: ["Rollout", "Pound", "Sing", "Rest"], actions: [300, 317, 319, 323] },
    Meta { pl: "Mt", name: "Mewtwo", tabs: ["SHADOW", "CONFUS", "TELEPT", "DISABL"], moves: ["Shadow Ball", "Confusion", "Teleport", "Disable"], actions: [295, 305, 307, 312] },
    Meta { pl: "Lg", name: "Luigi", tabs: ["FIREBL", "MISSL", "SUPER", "CYCLON"], moves: ["Fireball", "Green Missile", "Super Jump Punch", "Luigi Cyclone"], actions: [295, 297, 308, 310] },
    Meta { pl: "Ms", name: "Marth", tabs: ["BREAKR", "DANCE", "SLASH", "COUNTR"], moves: ["Shield Breaker", "Dancing Blade", "Dolphin Slash", "Counter"], actions: [295, 303, 321, 323] },
    Meta { pl: "Zd", name: "Zelda", tabs: ["NAYRU", "DINS", "FARORE", "TRNSFM"], moves: ["Nayru's Love", "Din's Fire", "Farore's Wind", "Transform"], actions: [295, 297, 303, 307] },
    Meta { pl: "Cl", name: "Young Link", tabs: ["BOW", "BOOMRG", "SPIN", "BOMB"], moves: ["Fire Bow", "Boomerang", "Spin Attack", "Bomb"], actions: [296, 302, 308, 310] },
    Meta { pl: "Dr", name: "Dr. Mario", tabs: ["PILL", "SHEET", "SUPER", "TORNDO"], moves: ["Megavitamin", "Super Sheet", "Super Jump Punch", "Dr. Tornado"], actions: [295, 297, 299, 301] },
    Meta { pl: "Fc", name: "Falco", tabs: ["LASER", "PHNTSM", "FIRE", "SHINE"], moves: ["Blaster", "Falco Phantasm", "Fire Bird", "Reflector"], actions: [295, 301, 307, 313] },
    Meta { pl: "Pc", name: "Pichu", tabs: ["TJOLT", "SKULL", "QUICK", "THUNDR"], moves: ["Thunder Jolt", "Skull Bash", "Quick Attack", "Thunder"], actions: [295, 297, 306, 312] },
    Meta { pl: "Gw", name: "Mr. G&W", tabs: ["CHEF", "JUDGE", "FIRE", "BUCKET"], moves: ["Chef", "Judge", "Fire", "Oil Panic"], actions: [295, 297, 315, 317] },
    Meta { pl: "Gn", name: "Ganondorf", tabs: ["PUNCH", "GERUDO", "DARKDV", "WIZFOT"], moves: ["Warlock Punch", "Gerudo Dragon", "Dark Dive", "Wizard's Foot"], actions: [301, 303, 307, 311] },
    Meta { pl: "Fe", name: "Roy", tabs: ["FLARE", "DBLED", "BLAZER", "COUNTR"], moves: ["Flare Blade", "Double-Edge", "Blazer", "Counter"], actions: [295, 303, 321, 323] },
];

pub static PROFILES: LazyLock<[FighterProfile; FIGHTER_COUNT]> = LazyLock::new(|| {
    std::array::from_fn(|fk| {
        let m = &META[fk];
        FighterProfile {
            fk,
            ck: CK_TO_FK.iter().position(|&f| f == fk),
            pl: m.pl,
            name: m.name,
            move_tabs: m.tabs,
            move_names: m.moves,
            special_actions: m.actions,
            is_spacie: matches!(fk, 1 | 22),
            silhouette_ink: fk == 24,
        }
    })
});

pub fn by_fk(fk: usize) -> Option<&'static FighterProfile> {
    PROFILES.get(fk)
}

pub fn by_ck(ck: usize) -> Option<&'static FighterProfile> {
    CK_TO_FK.get(ck).and_then(|&fk| by_fk(fk))
}

pub fn by_pl(pl: &str) -> Option<&'static FighterProfile> {
    PROFILES.iter().find(|p| p.pl == pl)
}

pub fn ck_to_fk(ck: usize) -> Option<usize> {
    CK_TO_FK.get(ck).copied()
}

pub fn fk_to_ck(fk: usize) -> Option<usize> {
    by_fk(fk).and_then(|p| p.ck)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_and_kinds_agree() {
        assert_eq!(by_pl("Fc").unwrap().ck, Some(20));
        assert_eq!(by_pl("Nn").unwrap().ck, None);
        assert!((0..CAST_COUNT).all(|ck| fk_to_ck(by_ck(ck).unwrap().fk) == Some(ck)));
    }
}
